"""Controlled denials. Build invalid records before hashing them."""
from copy import deepcopy

from records import (KEY, LOG, SCHEMA, Operation, Region, definition, exchange, identity, roll,
                     length, number, port, same, signature, tensor)
from precedence import cases, graph_checks
from rules import R, Rule
from storage import Store
from wire import SPEC, encode, frame, hexed, u64


def source_faults(sources):
    # §13.1, definitions. Finish each pass over *all* slots before the next.
    return [rule for predicate,rule in (
        (lambda slot: not slot,R.signature_unbound),
        (lambda slot: len(slot)>1,R.signature_multiple))
        if any(map(predicate,sources))]


def rejected(files, case, answer, also=None, **data):
    assert isinstance(answer,Rule)
    out = dict(schema=answer.schema,id=case,name=answer.name,reason=answer.reason,**data)
    if answer.phase:
        out['phase'] = answer.phase
    if also:
        assert isinstance(also,Rule)
        out['also'] = also
    files['refusals'].append(out)


def language(files, graphs):
    def fail(case,answer,also=None,**data):
        rejected(files,case,answer,also,**data)

    def wire(case,typ,data,answer,also=None,controls=None):
        fail(case,answer,also,type=typ,hex=data.hex(),**(dict(controls=controls) if also else {}))

    def reject_graph(case,g,answer,also=None,**kwargs):
        fail(case,answer,also,hex=encode('exchange',exchange(g)).hex(),
             type='exchange',**kwargs)

    fp = port(tensor('f32'))
    scalar = Region([fp])
    scalar.finish(scalar.params)
    good = exchange(scalar)
    wrong = hexed(bytes(32))
    fail('envelope-size',R.exchange_size,
         prefix=encode('exchange',good).hex(),pad_to=SPEC['limit']['exchange_bytes']+1)
    for k, (bad,answer) in enumerate([
            (['air-se/2',*good[1:]],R.profile),
            ([good[0],wrong,*good[2:]],R.schema),
            ([*good[:3],good[3]*2],R.duplicate),
            ([*good[:3],good[3][::-1]],R.order),
            ([*good[:3],good[3][1:]],R.missing_digest)]):
        fail('exchange-'+str(k),answer,type='exchange',hex=encode('exchange',bad).hex())
    broken = deepcopy(good)
    broken[3][0][1] = wrong
    fail('bad-entry',R.entry_digest,type='exchange',hex=encode('exchange',broken).hex())
    extra = [SCHEMA,1,fp]
    surplus = [['parameter'],identity('parameter',extra),hexed(encode('parameter',extra))]
    surplus_table = sorted([good[3][0],surplus],key=lambda r:r[1])+[good[3][1]]
    fail('unread-P',R.surplus,type='exchange',hex=encode('exchange',good[:3]+[surplus_table]).hex())
    # Inject graph faults after digest validation. R reaches D, D uses M
    # and P, and a cyclic M has R as its body. Q is never used.
    for missing,cycle,extra in [(1,0,0),(0,1,0),(0,0,1),(1,1,0),(0,1,1)]:
        nodes = ['M','D','R'] + ([] if missing else ['P']) + (['Q'] if extra else [])
        edges = [['R','D'],['D','M'],['D','P']] + ([['M','R']] if cycle else [])
        errors = list(graph_checks(nodes,edges,'R',False))
        ids = [{R.missing_digest:'dangling',R.cycle:'cycle',R.surplus:'surplus'}[r] for r in errors]
        fail('-before-'.join(ids) if len(ids)>1 else 'graph-'+ids[0],*errors,
             stage='after digest validation',defects=ids,root='R',nodes=nodes,edges=edges,
             **(dict(controls=['graph-'+k for k in ids]) if len(ids)>1 else {}))
    wire('over-limit-list','list(u8, axes)',u64(257)+frame([b'x']*257)[8:],R.count_limit)
    wire('short-list','list(u8, axes)',u64(1),R.short)
    wire('wrong-fields','pair',frame([b'x']),R.field_count)
    wire('wrong-width','pair',frame([b'xx',b'x']),R.field_length)
    wire('unknown-role','axis_role',bytes(12),R.tag)
    wire('boolean','bool',b'\x02',R.boolean)
    for s in [b'',b'\xc0\x80',b'\xed\xa0\x80']:
        wire('text-'+s.hex(),'text(text)',s,R.text)
    wire('set-order','set(u64, axes)',frame(map(u64,[1,256])),R.order)
    wire('set-double','set(u64, axes)',frame(map(u64,[1,1])),R.duplicate)
    wire('set-both','set(u64, axes)',frame(map(u64,[2,1,1])),R.duplicate,R.order,
         ['set-double','set-order'])
    wire('bad-tag','dim',b'\xff'*4+frame([u64(0)]),R.tag)
    wire('short-dim','dim',bytes(4)+u64(1),R.short)
    wire('tag-before-count','dim',b'\xff'*4+u64(1),R.tag,R.short,
         ['bad-tag','short-dim'])
    wire('limit-before-short','list(u8, axes)',u64(257),R.count_limit,
         R.short,['over-limit-list','short-list'])
    wire('short-pair','pair',u64(2),R.short)
    wire('three-fields','pair',frame([b'x']*3),R.field_count)
    wire('short-before-field-count','pair',u64(3),R.short,R.field_count,
         ['short-pair','three-fields'])
    wire('field-count-before-width','pair',frame([b'xx',b'x',b'x']),R.field_count,
         R.field_length,['three-fields','wrong-width'])
    wire('bad-set-width','set(u64, axes)',frame([u64(1),b'x']),R.field_length)
    wire('width-before-duplicate','set(u64, axes)',frame([u64(1),u64(1),b'x']),
         R.field_length,R.duplicate,['bad-set-width','set-double'])
    lit = lambda x:['literal',x]
    L = length(0)
    for key,typ,v in [
        ('closed-add','dim',['add',lit(1),lit(2)]),
        ('equal-order','constraint',['equal',lit(2),L]),
        ('within-single','constraint',['within',L,[lit(2),lit(2)]]),
        ('range-spelling','length',['open',[L,L]]),
        ('default-bounds','setting_type',['number',['u8'],0,None]),
        ('zero-start','start',['literal','0x00000000']),
        ('zero-reset','reset',['literal','0x00000000']),
        ('empty-start','start',['literal','0x']),
        ('single-entry','interface',[[],[['equal',L,lit(2)]]])]:
        wire(key,typ,encode(typ,v),R.spelling)
    state = deepcopy(graphs['state-zeros'].value)
    state[5] = [['zeros']]
    wire('reset-repeats-start','region',encode('region',state),R.spelling)
    # The outer region must be fully read before comparing reset and start.
    for repeated in (False,True):
        rec = state if repeated else graphs['state-zeros'].value
        data = encode('region',rec)
        end = encode('list(yield, ports)',rec[-1])
        assert data.endswith(end)
        short = data[:-len(end)-8] + u64(8) + u64(2)
        if repeated:
            wire('bad-region-before-reset','region',short,R.short,
                 R.spelling,['bad-region','reset-repeats-start'])
        else:
            wire('bad-region','region',short,R.short)
    for left in (L,lit(1)):
        right = encode('dim',lit(2))[:4]+frame([bytes(7)])
        data = encode('dim',['add',left,lit(2)])[:4]+frame([encode('dim',left),right])
        if left==L:
            wire('bad-add-field','dim',data,R.field_length)
        else:
            wire('field-before-spelling','dim',data,R.field_length,
                 R.spelling,['bad-add-field','closed-add'])
    simple = deepcopy(same().value)
    simple[2] = 'copy_fixture'
    def modified(*edits):
        rec = deepcopy(simple)
        for i,(path,v) in enumerate(edits):
            for other,_ in edits[:i]:
                assert path[:len(other)]!=other and other[:len(path)]!=path, (path,other)
            dst = rec
            for i in path[:-1]:
                dst = dst[i]
            dst[path[-1]] = v
        g = Region([port(tensor('f32',3))])
        return g.finish(g.row(Operation(rec,same().body),g.params,[g.params[0].port]))

    # Each mutation has its own rehashed, reachable body.
    definitions = [
        ('form',R.form,([6],['builtin','mf.test/copy_fixture@1'])),
        ('binders',R.binders,([4,0,0,0],[])),
        ('defaults',R.defaults,([5],[['required']])),
        ('rule',R.rule,([6],['table',[1,[]]])),
        ('dependencies',R.dependencies,([16],[])),
        ('claim',R.claim,([14],[True])),
        ('unbound',R.signature_unbound,([4,4],[[]])),
        ('multiple',R.signature_multiple,([4,4,0],[['operand',0,[0]],['result',0,[0]]])),
        ('empty',R.signature_empty,([4,5],[['within',L,[lit(3),lit(2)]]])),
        ('shape',R.signature_shape,([4,5],[['divisible',L,0]])),
        ('product',R.signature_product,([4,5],[['divisible',['scale',2**62,['scale',4,L]],2]])),
        ('spelling',R.signature_spelling,([4,5],[['conditioned',L,lit(2),[]]]))]
    for key,answer,edit in definitions:
        reject_graph('definition-'+key,modified(edit),answer)
    for key,domain in [('unsorted',['f32','f64']),('duplicate',['f32','f32'])]:
        reject_graph('domain-'+key,modified(([4,0,0,0],[[t] for t in domain])),
                     R.binders)
    for i,j in [(0,1),(1,2),(2,6),(7,8),(8,3),(3,4),(4,5)]:
        a,b = definitions[i],definitions[j]
        reject_graph('definition-'+a[0]+'-before-'+b[0],modified(a[2],b[2]),a[1],b[1],
                     controls=['definition-'+a[0],'definition-'+b[0]])
    # Signature checks precede use of the definition. Keep the operand's
    # variable and length in scope even when the result type is unsupported.
    def ports(*errors):
        arg = port(tensor(0,L,unit='s' if 'unit' in errors else None))
        dim = length(1) if 'length' in errors else ['quotient',L,0] if 'divisor' in errors else L
        typ = ['term','expr'] if 'type' in errors else tensor(0,dim,floor='f32' if 'floor' in errors else None)
        result = port(typ,'input' if 'role' in errors else 'value','y' if 'name' in errors else None)
        return modified(([4,1,0,1],arg),([4,2,0,1],result))

    port_errors = dict(unit=R.signature_unit,type=R.signature_operation,role=R.signature_role,
                       name=R.signature_role,length=R.signature_dangling,floor=R.signature_floor,
                       divisor=R.signature_shape)
    for key,answer in port_errors.items():
        reject_graph('signature-'+key,ports(key),answer)
    for a,b in [('unit','type'),('type','role'),('role','length'),('length','floor'),('floor','divisor')]:
        reject_graph('signature-'+a+'-before-'+b,ports(a,b),port_errors[a],port_errors[b],
                     controls=['signature-'+a,'signature-'+b])

    # §6.1 and §6.5. These are literal counts at registration, before
    # any row supplies settings or declares its list of results.
    over = SPEC['limit']['results']+1
    for label,n,emitted in [('zero',0,0),('over',over,over),('disagrees',2,1)]:
        fail('definition-count-'+label,R.signature_count,stage='definition result count',defects=['repeat count'],
             submitted=dict(result=['repeat',fp,['int',n]],emit=['int',emitted]))

    # Both orders of the same two faults. The first bad slot alone
    # cannot determine the answer (section 13.1, definitions).
    formal = port(tensor(0,L,length(1)))
    body = Region([formal],2)
    body.finish(body.params)
    for first,suffix in [(0,''),(1,'-reversed')]:
        ids = ['two-lengths-unbound'+suffix,'two-lengths-multiple'+suffix]
        for counts in ((0,1),(1,2),(0,2)):
            sources = [[['operand',0,[i]],['result',0,[i]]][:counts[i^first]] for i in range(2)]
            sig = signature([formal],[formal],domain=['f32'],lengths=sources)
            op = definition('mf.test/two_lengths',body,sig,['match'])
            g = Region([port(tensor('f32',3,4))])
            g.finish(g.row(op,g.params,[g.params[0].port]))
            errors = source_faults(sig[4])
            if len(errors)==2:
                reject_graph('definition-unbound-before-multiple'+suffix,g,*errors,controls=ids)
            else:
                reject_graph(ids[int(2 in counts)],g,*errors)
    def rights_case(key,graph,answer):
        # §13.1. Use of an unregistered M fails before its rights check.
        reject_graph(key,graph,R.operation,rights=[])
        files['definition-tests'].append(dict(id=key,source='refusals',expected=answer,
                                              phase=answer.phase,rights=[],inspect='accept'))

    rights_case('unapproved-promise',modified(([14],[True]*13)),R.promise_right)
    kp, words = port(KEY),port(tensor('u32',2))
    body = Region([kp])
    body.finish(body.row('key_open',body.params,[words]))
    op = definition('mf.test/key_reader',body,signature([kp],[words]),['match'])
    g = Region([kp])
    rights_case('key-right',g.finish(g.row(op,g.params,[words])),R.key_right)
    reject_graph('raw-key-program',body,R.open_program,mode='program')
    g = Region([],1)
    reject_graph('open-root',g.finish(g.row('positions',[],[port(tensor('i64',L))])),
                 R.program_unbound,mode='program')
    for name,p,answer in [
        ('key-version',port(['key','threefry2x32',2]),R.operation),
        ('wrong-role',port(tensor('f32'),'output'),R.role),
        ('int-floor',port(tensor('i32',floor='f32')),R.floor),
        ('decay-floor',port(tensor('f32'),'decay'),R.floor),
        ('dangling-length',port(tensor('i32',L)),R.dangling),
        ('negative',port(tensor('f32',-1)),R.shape),
        ('state-link',port(['state',tensor('i32')],['state',['recurrent'],1]),R.state)]:
        g = Region([p])
        reject_graph(name,g.finish(g.params),answer)
    for i in range(5):
        dims = [65536]*4
        dims.insert(i,0)
        g = Region([port(tensor('f32',*dims))])
        reject_graph('product-zero-'+str(i),g.finish(g.params),R.product)
    for name,kind,answer in [('key',kp,R.key),('log',LOG,R.token)]:
        g = Region([kind])
        reject_graph(name+'-twice',g.finish(g.params*2),answer)
    g = Region([fp],strict=True)
    reject_graph('unexpected-strict',g.finish(g.params),R.strict)
    for case,settings in [('negative',lit(-1)),('divisor',['quotient',L,0])]:
        g = Region([port(tensor('i32',L))],1)
        reject_graph('setting-'+case,g.finish(g.row('extent',[],[port(tensor('i64'))],
                     [['length',settings]])),R.shape)
    for key,answer,types in [('element',R.element,[tensor('bool')]*2),
                             ('unit',R.unit,[tensor('f32',unit='kg'),tensor('f32')]),
                             ('count',R.count,[tensor('f32')])]:
        g = Region([port(v) for v in types])
        reject_graph(key,g.finish(g.row('sub',g.params,[port(types[0])])),answer)
    g = Region([port(tensor('f32',length(1),L))],2)
    reject_graph('numbering',g.finish(g.params),R.numbering)
    for key,answer,count in [('ties',R.ties,7),
            ('conditioned',R.scope_spelling,1),('empty',R.use_empty,1),
            ('fresh-entry',R.row_unbound,1)]:
        g = Region([fp],count)
        entry = []
        if key=='ties':
            g.scope[1] = [['divisible',length(i),2] for i in range(count)]
        elif key=='conditioned':
            g.scope[1] = [['conditioned',L,lit(2),[]]]
        elif key=='empty':
            g.scope[0][0][1] = [lit(3),lit(2)]
        else:
            g.scope[0][0] = ['fresh',[lit(0),lit(4)]]
            entry = [['divisible',L,2]]
        reject_graph('region-'+key,g.finish(g.params,entry=entry),answer)
    g = Region([fp])
    reject_graph('extra-instance',g.finish(g.row('add',g.params*2,[fp],instance=0)),
                 R.setting)
    for k,unit in [('no-slices',False),('condition-unit',True)]:
        child = Region([fp])
        child.finish(child.params)
        if unit:
            g = Region([port(tensor('bool',unit='s')),fp])
            y = g.row('cond',g.params,[fp],children=[child,child])
            ans, use = R.unit,'condition_unit'
        else:
            g = Region([fp])
            y = g.row('map',g.params,[port(tensor('f32',3))],[number('u64',0),number('u8',0)],[child])
            ans, use = R.setting,'map_without_slices'
        reject_graph(k,g.finish(y),ans,refused_use=use)
    from weights import table_op
    matrix = port(tensor('f32',2,3))
    for name,op,actual,out,answer in [
        ('axis-repeat',table_op('reduce_max'),[['axes',[0,0]]],port(tensor('f32',3)),R.repeated_axis),
        ('axis-missing',roll(),[number('u8',2),number('i32',1)],matrix,R.axis),
        ('elements',table_op('reshape'),[],port(tensor('f32',7)),R.elements),
        ('permutation',table_op('transpose'),[['numbers',['u8'],['0x00','0x02']]],matrix,R.permutation)]:
        g = Region([matrix])
        reject_graph(name,g.finish(g.row(op,g.params,[out],actual)),answer)
    g = Region([fp])
    g.params[0].ref[-1] = 1
    reject_graph('bad-result-port',g.finish(g.row('sub',g.params*2,[fp])),R.dangling)
    c = Region([fp],strict=True)
    c.finish(c.params)
    g = Region([fp],strict=True,stop=True)
    index, = g.row('const',[],[port(tensor('i32'))],[['literal','0x02000000']])
    y = g.row('switch',[index,*g.params],[fp],children=[c,c],strict=True)
    reject_graph('outside',g.finish(y),R.outside)
    g = Region([fp])
    c = Region([fp])
    c.finish(c.params)
    y = g.row('scan',g.params,[fp],[number('u64',1),number('u64',0),number('u8',0),
                                   number('bool',0)],[c])
    reject_graph('scan-zero',g.finish(y),R.setting)
    for bad_child,bad_parent in [(1,0),(0,1),(1,1)]:
        actual = port(tensor('f32',1))
        child = Region([actual])
        if bad_child:
            child.scope[1] = [['divisible',lit(1),2]]
        child.finish(child.params)
        parent = Region([] if bad_parent else [actual])
        parent.finish(parent.row('call',parent.params,[actual],children=[child]))
        if bad_child and bad_parent:
            reject_graph('bad-child-and-parent',parent,R.shape,R.count,
                         controls=['bad-child','bad-parent'])
        elif bad_child:
            reject_graph('bad-child',parent,R.shape)
        else:
            reject_graph('bad-parent',parent,R.count)
    p = port(['state',KEY],['state',['recurrent'],1])
    g = Region([p])
    key, = g.row('state_read',g.params,[kp])
    reject_graph('key-read-unchanged',g.finish([*g.params,key],[p,kp],[[0,0]],
                                             [['given']],[['never']]),R.key)
    g = Region([fp,LOG])
    reject_graph('lost-log',g.finish(g.params[:1]),R.token)
    for loop in ('map','scan','while'):
        # The root also yields its state unchanged. The child accepts a
        # value-role state and the only illegal use is the constant slot.
        state = port(['state',tensor('i32')],['state',['recurrent'],1])
        cond = port(tensor('bool'))
        lane = Region([cond,port(state[0])],strict=loop=='while')
        lane.finish(lane.params[:1])
        children = [lane]
        if loop=='while':
            test = Region([cond],strict=True)
            test.finish(test.params)
            children = [test,lane]
            settings = [number('u64',1),number('u64',2)]
            p = cond
        else:
            p = port(tensor('bool',2))
            settings = [number('u64',1),number('u8',0)]
            if loop=='scan':
                settings = [number('u64',0),*settings,number('bool',0)]
        g = Region([p,state],strict=loop=='while',stop=loop=='while')
        y = g.row(loop,g.params,[p],settings,children,strict=loop=='while')
        reject_graph(loop+'-state-constant',g.finish(y+g.params[1:],[p,state],[[1,1]],
                     [['given']],[['never']]),R.state)
    fail('two-fresh',R.row_multiple,
         submitted='call(prefix,k) -> i32[M], call(prefix,j) -> i32[M], M fresh')
    for key,delay,reset in [('key-reset',1,'start'),('key-delay',2,'never')]:
        p = port(['state',KEY],['state',['recurrent'],delay])
        g = Region([p])
        reject_graph(key,g.finish(g.params,[p],[[0,0]],[['given']],[[reset]]),R.state)
    st = port(['state',['tuple',[['tuple',[['state',tensor('i32')]]]]]],['state',['recurrent'],1])
    g = Region([st])
    reject_graph('state-inside-tuple',g.finish(g.params,[st],[[0,0]],[['given']],[['never']]),
                 R.operation)
    leaf = Region([fp])
    leaf.finish(leaf.params)
    # §10.5. A leaf alone has no calls. Each wrapper adds one level.
    for depth in range(1,66):
        g = Region([fp])
        leaf = g.finish(g.row('call',g.params,[fp],children=[leaf]))
        if depth>=64:
            files['depth'].append(dict(type='region',depth=depth,
                exchange=encode('exchange',exchange(leaf)).hex(),
                expected='accept' if depth==64 else R.nesting))
    reject_graph('nesting',leaf,R.nesting)
    for row in SPEC['inventory']['map']:
        if 'refused' in row:
            op = row.split(':')[0]
            fail('inventory-'+op,R.operation,submitted=op+'@1')
    for key,rules,data in cases():
        fail(key,*rules,**data)


def stored(files,graphs,objects):
    def fail(key,answer,also=None,**data):
        rejected(files,key,answer,also,**data)

    answers = {'number':R.number,'short':R.object_short,'surplus':R.object_surplus,
               'flag':R.flag,'limit':R.storage_limit,'header':R.header,
               'kind':R.kind,'missing':R.missing_object,'object':R.object_digest,
               'root':R.root}
    answers.update(dictionary=R.dictionary,cut=R.cut,tree=R.tree,order=R.row_order,
                   strict=R.strict_storage,instance=R.instance,meaning=R.meaning,summary=R.summary)
    for key in ('kind-link','port-link','zero-link','dangling-link','shared'):
        answers[key] = R.link
    answers['parameter-cut'] = R.cut
    for key,base in [('row-tree','tree'),('gap-tree','tree'),('row-dictionary','dictionary'),
                     ('dependency','meaning'),('profile-id','header'),('page-surplus','surplus'),
                     ('meaning-surplus','surplus'),('row-surplus','surplus'),('aux-surplus','surplus')]:
        answers[key] = answers[base]
    answers.update({'child-summary':answers['summary'],'aux-header':answers['header'],
                    'head-id':answers['object']})
    def mutation(key,second=None):
        edits = {key,second}
        base = 'chain-300-7' if edits & {'shared','gap-tree'} else 'emit-first'
        graph = graphs[base]
        s = Store(edits)
        h = s.region(graph)
        objects.update(s.objects)
        data = dict(stored=h.hex(),base=base,objects=sorted(s.objects),
                    root=hexed(bytes(32)) if 'root' in edits else graph.root)
        if 'missing' in edits:
            data['objects'].remove(s.profile.hex())
        if 'head-id' in edits:
            # Supply the faulty head bytes at a different requested ID.
            other = Store()
            wrong = other.region(graphs['emit-last']).hex()
            objects[wrong] = other.objects[wrong]
            data['objects'].remove(h.hex())
            data['objects'] = sorted([*data['objects'],wrong])
            data['stored'] = wrong
            data['replace'] = {wrong:s.objects[h.hex()][1]}
        if 'object' in edits:
            data['replace'] = {s.profile.hex():'00'}
        if second:
            data['controls'] = [key,second]
        fail(key+('-before-'+second if second else ''),answers[key],answers.get(second),**data)
    for key in answers:
        mutation(key)
    for a,b in [('head-id','header'),('aux-header','kind'),('kind','flag'),
                ('flag','child-summary'),('child-summary','strict'),('object','kind'),('header','short'),
                ('profile-id','surplus'),('surplus','missing'),
                ('missing','kind'),('limit','missing'),('dictionary','flag'),('instance','flag'),
                ('page-surplus','dictionary'),('row-surplus','row-dictionary'),
                ('instance','row-surplus'),('row-dictionary','meaning'),('meaning','dependency'),
                ('meaning-surplus','meaning'),('meaning-surplus','dependency'),('flag','aux-surplus'),
                ('flag','strict'),('strict','port-link'),('kind-link','order'),('order','parameter-cut'),
                ('parameter-cut','tree'),('tree','cut'),('order','cut'),('parameter-cut','cut'),
                ('cut','row-tree'),('cut','summary'),('tree','summary'),('row-tree','summary'),
                ('summary','root')]:
        mutation(a,b)
    for cycle,missing in [(1,0),(0,1),(1,1)]:
        ids = ['recursive-object','later-missing']
        edges = [['A','B'],['A','C']]+([['B','A']] if cycle else [])
        nodes = ['A','B']+([] if missing else ['C'])
        fail('cycle-before-missing' if missing and cycle else ids[missing],
             *graph_checks(nodes,edges,'A',True),stage='after ID validation',
             defects=ids if missing and cycle else [ids[missing]],
             root='A',edges=edges,nodes=nodes,**(dict(controls=ids) if missing and cycle else {}))
    g = graphs['emit-first']
    for k in ('order','provenance','double','generation','parents'):
        s = Store()
        key = s.region(g)
        parent = s.manifest(key,g.root)
        parents = [parent,parent] if k=='parents' else [parent]
        rev = s.manifest(key,g.root,parents,2 if k=='generation' else 1,bad=k)
        objects.update(s.objects)
        fail('manifest-'+k,R.manifest,manifest=rev.hex(),objects=sorted(s.objects))
    for kind,first,second in [('profile',R.header,'generation'),
                              ('order',R.manifest,'open')]:
        for left,right in [(True,False),(False,True),(True,True)]:
            if (left and not right and kind=='order') or (right and not left and second=='generation'):
                continue  # already emitted above
            s = Store()
            key = s.region(g)
            parent = s.manifest(key,g.root)
            rev = s.manifest(key,g.root,[parent],2 if right and second=='generation' else 1,
                             bad='order' if left and kind=='order' else None)
            if left and kind=='profile':
                raw = bytes.fromhex(s.objects[rev.hex()][1])
                rev = s.put('manifest',raw.replace(s.profile,bytes(32)))
            if right and second=='open':
                del s.objects[s.profile.hex()]
            objects.update(s.objects)
            ids = ['manifest-'+kind,'manifest-'+second]
            later = R.missing_object if second=='open' else R.manifest
            data = dict(manifest=rev.hex(),objects=sorted(s.objects))
            if left and right:
                fail(ids[0]+'-before-'+second,first,later,controls=ids,**data)
            else:
                fail(ids[0] if left else ids[1],first if left else later,**data)
    # A valid storage encoding can still fail the language's region pass.
    for error in ('tree','language','summary','tree-before-language','language-before-summary'):
        edits = error.split('-before-')
        g = Region([port(tensor('f32',-1 if 'language' in edits else 1))])
        g.finish(g.params)
        s = Store(edits)
        key = s.region(g)
        objects.update(s.objects)
        data = dict(stored=key.hex(),objects=sorted(s.objects),root=g.root)
        if error.startswith('language'):
            rejected(files,error,R.shape,
                     **(dict(also=answers['summary'],controls=['language','simple-summary'])
                        if len(edits)==2 else {}),**data)
        elif len(edits)==2:
            fail(error,answers['tree'],R.shape,controls=['simple-tree','language'],**data)
        else:
            fail('simple-'+error,answers[error],**data)
    for i in (4,5,7,8,9):
        s = Store()
        key = s.aux(i,b'')
        fail('aux-'+str(i),R.kind,stage='record auxiliary',defects=['kind'],hex=s.objects[key.hex()][1])
