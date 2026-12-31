"""Controlled denials. Build invalid records before hashing them."""
from copy import deepcopy

from records import (KEY, LOG, SCHEMA, Operation, Region, definition, exchange, identity, roll,
                     length, number, port, same, signature, tensor)
from storage import Store
from wire import SPEC, STORAGE, encode, frame, hexed, u64


def rejected(files, schema, name, reason, case, phase=None, also=None, **data):
    spec = SPEC if schema=='air' else STORAGE
    assert any((r['name'],r['reason'],r.get('phase'))==(name,reason,phase) for r in spec['refusal'])
    out = dict(schema=schema,id=case,name=name,reason=reason,**data)
    if phase:
        out['phase'] = phase
    if also:
        out['also'] = also
    files['refusals'].append(out)


def language(files, graphs):
    def fail(case,phase,answer,also=None,**data):
        name,reason = answer.split('/')
        rejected(files,'air',name,reason,case,phase,also,**data)

    def wire(case,typ,data,answer,also=None,controls=None):
        fail(case,2,answer,also,type=typ,hex=data.hex(),**(dict(controls=controls) if also else {}))

    def reject_graph(case,g,answer,phase=5,also=None,**kwargs):
        fail(case,phase,answer,also,hex=encode('exchange',exchange(g)).hex(),
             type='exchange',**kwargs)

    fp = port(tensor('f32'))
    scalar = Region([fp])
    scalar.finish(scalar.params)
    good = exchange(scalar)
    wrong = hexed(bytes(32))
    fail('envelope-size',1,'LimitExceeded/exchange bytes',
         prefix=encode('exchange',good).hex(),pad_to=SPEC['limit']['exchange_bytes']+1)
    for k, (bad,phase,answer) in enumerate([
            (['air-se/2',*good[1:]],1,'ProfileUnknown/profile'),
            ([good[0],wrong,*good[2:]],1,'ProfileUnknown/schema'),
            ([*good[:3],good[3]*2],2,'Duplicate/entry'),
            ([*good[:3],good[3][::-1]],2,'NotCanonical/order'),
            ([*good[:3],good[3][1:]],3,'Dangling/digest')]):
        fail('exchange-'+str(k),phase,answer,type='exchange',hex=encode('exchange',bad).hex())
    broken = deepcopy(good)
    broken[3][0][1] = wrong
    fail('bad-entry',3,'DigestMismatch/entry',type='exchange',hex=encode('exchange',broken).hex())
    extra = [SCHEMA,1,fp]
    surplus = [['parameter'],identity('parameter',extra),hexed(encode('parameter',extra))]
    surplus_table = sorted([good[3][0],surplus],key=lambda r:r[1])+[good[3][1]]
    fail('unread-P',3,'Surplus/entry',type='exchange',hex=encode('exchange',good[:3]+[surplus_table]).hex())
    # Inject graph faults after digest validation. R reaches D, D uses M
    # and P, and a cyclic M has R as its body. Q is never used.
    for missing,cycle,extra in [(1,0,0),(0,1,0),(0,0,1),(1,1,0),(0,1,1)]:
        errors = [(name,answer) for flag,name,answer in [
            (missing,'dangling','Dangling/digest'),(cycle,'cycle','Cyclic/digest'),
            (extra,'surplus','Surplus/entry')] if flag]
        nodes = ['M','D','R'] + ([] if missing else ['P']) + (['Q'] if extra else [])
        edges = [['R','D'],['D','M'],['D','P']] + ([['M','R']] if cycle else [])
        fail('-before-'.join(k for k,_ in errors) if len(errors)>1 else 'graph-'+errors[0][0],
             3,errors[0][1],stage='after digest validation',root='R',nodes=nodes,edges=edges,
             **(dict(also=errors[1][1],controls=['graph-'+k for k,_ in errors]) if len(errors)>1 else {}))
    wire('over-limit-list','list(u8, axes)',u64(257)+frame([b'x']*257)[8:],'LimitExceeded/count or length')
    wire('short-list','list(u8, axes)',u64(1),'Malformed/short')
    wire('wrong-fields','pair',frame([b'x']),'Malformed/field count')
    wire('wrong-width','pair',frame([b'xx',b'x']),'Malformed/field length')
    wire('unknown-role','axis_role',bytes(12),'Malformed/tag')
    wire('boolean','bool',b'\x02','Malformed/boolean')
    for s in [b'',b'\xc0\x80',b'\xed\xa0\x80']:
        wire('text-'+s.hex(),'text(text)',s,'Malformed/text')
    wire('set-order','set(u64, axes)',frame(map(u64,[1,256])),'NotCanonical/order')
    wire('set-double','set(u64, axes)',frame(map(u64,[1,1])),'Duplicate/entry')
    wire('set-both','set(u64, axes)',frame(map(u64,[2,1,1])),'Duplicate/entry','NotCanonical/order',
         ['set-double','set-order'])
    wire('bad-tag','dim',b'\xff'*4+frame([u64(0)]),'Malformed/tag')
    wire('short-dim','dim',bytes(4)+u64(1),'Malformed/short')
    wire('tag-before-count','dim',b'\xff'*4+u64(1),'Malformed/tag','Malformed/short',
         ['bad-tag','short-dim'])
    wire('limit-before-short','list(u8, axes)',u64(257),'LimitExceeded/count or length',
         'Malformed/short',['over-limit-list','short-list'])
    wire('short-pair','pair',u64(2),'Malformed/short')
    wire('three-fields','pair',frame([b'x']*3),'Malformed/field count')
    wire('short-before-field-count','pair',u64(3),'Malformed/short','Malformed/field count',
         ['short-pair','three-fields'])
    wire('field-count-before-width','pair',frame([b'xx',b'x',b'x']),'Malformed/field count',
         'Malformed/field length',['three-fields','wrong-width'])
    wire('bad-set-width','set(u64, axes)',frame([b'x',u64(1)]),'Malformed/field length')
    wire('width-before-duplicate','set(u64, axes)',frame([u64(1),u64(1),b'x']),
         'Malformed/field length','Duplicate/entry',['bad-set-width','set-double'])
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
        wire(key,typ,encode(typ,v),'NotCanonical/spelling')
    state = deepcopy(graphs['state-zeros'].value)
    state[5] = [['zeros']]
    wire('reset-repeats-start','region',encode('region',state),'NotCanonical/spelling')
    # The outer region must be fully read before comparing reset and start.
    for repeated in (False,True):
        rec = state if repeated else graphs['state-zeros'].value
        data = encode('region',rec)
        end = encode('list(yield, ports)',rec[-1])
        assert data.endswith(end)
        short = data[:-len(end)] + u64(2)
        if repeated:
            wire('bad-region-before-reset','region',short,'Malformed/short',
                 'NotCanonical/spelling',['bad-region','reset-repeats-start'])
        else:
            wire('bad-region','region',short,'Malformed/short')
    for left in (L,lit(1)):
        right = encode('dim',lit(2))[:4]+frame([bytes(7)])
        data = encode('dim',['add',left,lit(2)])[:4]+frame([encode('dim',left),right])
        if left==L:
            wire('bad-add-field','dim',data,'Malformed/field length')
        else:
            wire('field-before-spelling','dim',data,'Malformed/field length',
                 'NotCanonical/spelling',['bad-add-field','closed-add'])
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
        ('form','DefinitionInvalid/form',([6],['builtin','mf.test/copy_fixture@1'])),
        ('binders','DefinitionInvalid/binders',([4,0,0,0],[])),
        ('defaults','DefinitionInvalid/defaults',([5],[['required']])),
        ('rule','DefinitionInvalid/rule',([6],['table',[1,[]]])),
        ('dependencies','DefinitionInvalid/dependencies',([16],[])),
        ('claim','DefinitionInvalid/claim',([14],[True])),
        ('unbound','ShapeMismatch/unbound length',([4,4],[[]])),
        ('multiple','ShapeMismatch/multiple length sources',([4,4,0],[['operand',0,[0]],['result',0,[0]]])),
        ('empty','ShapeMismatch/empty range',([4,5],[['within',L,[lit(3),lit(2)]]])),
        ('shape','ShapeMismatch/shape',([4,5],[['divisible',L,0]])),
        ('product','ProductTooLarge/i64',([4,5],[['divisible',['scale',2**62,['scale',4,L]],2]])),
        ('spelling','NotCanonical/spelling',([4,5],[['conditioned',L,lit(2),[]]]))]
    for key,answer,edit in definitions:
        reject_graph('definition-'+key,modified(edit),answer,4)
    for key,domain in [('unsorted',['f32','f64']),('duplicate',['f32','f32'])]:
        reject_graph('domain-'+key,modified(([4,0,0,0],[[t] for t in domain])),
                     'DefinitionInvalid/binders',4)
    for i,j in [(0,1),(1,2),(2,6),(7,8),(8,3),(3,4),(4,5)]:
        a,b = definitions[i],definitions[j]
        reject_graph('definition-'+a[0]+'-before-'+b[0],modified(a[2],b[2]),a[1],4,b[1],
                     controls=['definition-'+a[0],'definition-'+b[0]])
    # Two independent lengths. Never replace a list and then mutate a child
    # of that same list. A single signature must expose both source defects.
    formal = port(tensor(0,L,length(1)))
    body = Region([formal],2)
    body.finish(body.params)
    for missing,duplicate in [(True,False),(False,True),(True,True)]:
        sources = [([] if missing else [['operand',0,[0]]]),[['operand',0,[1]]]]
        if duplicate:
            sources[1].append(['result',0,[1]])
        sig = signature([formal],[formal],domain=['f32'],lengths=sources)
        op = definition('mf.test/two_lengths',body,sig,['match'])
        g = Region([port(tensor('f32',3,4))])
        g.finish(g.row(op,g.params,[g.params[0].port]))
        ids = ['two-lengths-unbound','two-lengths-multiple']
        if missing and duplicate:
            reject_graph('definition-unbound-before-multiple',g,definitions[6][1],4,
                         definitions[7][1],controls=ids)
        else:
            reject_graph(ids[int(duplicate)],g,definitions[6+int(duplicate)][1],4)
    reject_graph('unapproved-promise',modified(([14],[True]*13)),'NotApproved/promise',6,
                 rights=[],inspect='accept')
    kp, words = port(KEY),port(tensor('u32',2))
    body = Region([kp])
    body.finish(body.row('key_open',body.params,[words]))
    op = definition('mf.test/key_reader',body,signature([kp],[words]),['match'])
    g = Region([kp])
    reject_graph('key-right',g.finish(g.row(op,g.params,[words])),'NotApproved/key',6,
                 rights=[],inspect='accept')
    reject_graph('raw-key-program',body,'Unsupported/open program',7,mode='program')
    g = Region([],1)
    reject_graph('open-root',g.finish(g.row('positions',[],[port(tensor('i64',L))])),
                 'ShapeMismatch/unbound length',7,mode='program')
    for name,p,answer in [
        ('key-version',port(['key','threefry2x32',2]),'Unsupported/operation'),
        ('wrong-role',port(tensor('f32'),'output'),'PortMismatch/role'),
        ('int-floor',port(tensor('i32',floor='f32')),'FloorMismatch/floor'),
        ('decay-floor',port(tensor('f32'),'decay'),'FloorMismatch/floor'),
        ('dangling-length',port(tensor('i32',L)),'Dangling/port'),
        ('negative',port(tensor('f32',-1)),'ShapeMismatch/shape'),
        ('state-link',port(['state',tensor('i32')],['state',['recurrent'],1]),'StateMisused/state')]:
        g = Region([p])
        reject_graph(name,g.finish(g.params),answer)
    for i in range(5):
        dims = [65536]*4
        dims.insert(i,0)
        g = Region([port(tensor('f32',*dims))])
        reject_graph('product-zero-'+str(i),g.finish(g.params),'ProductTooLarge/i64')
    for name,kind,answer in [('key',kp,'KeyReused/key'),('log',LOG,'TokenMisused/token')]:
        g = Region([kind])
        reject_graph(name+'-twice',g.finish(g.params*2),answer)
    g = Region([fp],strict=True)
    reject_graph('unexpected-strict',g.finish(g.params),'OrderMismatch/strict')
    for case,settings in [('negative',lit(-1)),('divisor',['quotient',L,0])]:
        g = Region([port(tensor('i32',L))],1)
        reject_graph('setting-'+case,g.finish(g.row('extent',[],[port(tensor('i64'))],
                     [['length',settings]])),'ShapeMismatch/shape')
    for key,answer,types in [('element','Unsupported/element type',[tensor('bool')]*2),
                             ('unit','UnitMismatch/unit',[tensor('f32',unit='kg'),tensor('f32')]),
                             ('count','PortMismatch/count',[tensor('f32')])]:
        g = Region([port(v) for v in types])
        reject_graph(key,g.finish(g.row('sub',g.params,[port(types[0])])),answer)
    g = Region([port(tensor('f32',length(1),L))],2)
    reject_graph('numbering',g.finish(g.params),'NotCanonical/numbering')
    for key,answer,count in [('ties','LimitExceeded/tied lengths',7),
            ('conditioned','NotCanonical/spelling',1),('empty','ShapeMismatch/empty range',1),
            ('fresh-entry','ShapeMismatch/unbound length',1)]:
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
                 'SettingInvalid/type')
    for k,unit in [('no-slices',False),('condition-unit',True)]:
        child = Region([fp])
        child.finish(child.params)
        if unit:
            g = Region([port(tensor('bool',unit='s')),fp])
            y = g.row('cond',g.params,[fp],children=[child,child])
            ans, use = 'UnitMismatch/unit','condition_unit'
        else:
            g = Region([fp])
            y = g.row('map',g.params,[port(tensor('f32',3))],[number('u64',0),number('u8',0)],[child])
            ans, use = 'SettingInvalid/type','map_without_slices'
        reject_graph(k,g.finish(y),ans,refused_use=use)
    from weights import table_op
    matrix = port(tensor('f32',2,3))
    for name,op,actual,out,answer in [
        ('axis-repeat',table_op('reduce_max'),[['axes',[0,0]]],port(tensor('f32',3)),'AxisRepeated/axes'),
        ('axis-missing',roll(),[number('u8',2),number('i32',1)],matrix,'AxisMissing/axis'),
        ('elements',table_op('reshape'),[],port(tensor('f32',7)),'ElementCount/elements'),
        ('permutation',table_op('transpose'),[['numbers',['u8'],['0x00','0x02']]],matrix,'NotPermutation/axes')]:
        g = Region([matrix])
        reject_graph(name,g.finish(g.row(op,g.params,[out],actual)),answer)
    g = Region([fp])
    g.params[0].ref[-1] = 1
    reject_graph('bad-result-port',g.finish(g.row('sub',g.params*2,[fp])),'Dangling/port')
    c = Region([fp],strict=True)
    c.finish(c.params)
    g = Region([fp],strict=True,stop=True)
    index, = g.row('const',[],[port(tensor('i32'))],[['literal','0x02000000']])
    y = g.row('switch',[index,*g.params],[fp],children=[c,c],strict=True)
    reject_graph('outside',g.finish(y),'SwitchIndexOutside/index')
    g = Region([fp])
    c = Region([fp])
    c.finish(c.params)
    y = g.row('scan',g.params,[fp],[number('u64',1),number('u64',0),number('u8',0),
                                   number('bool',0)],[c])
    reject_graph('scan-zero',g.finish(y),'SettingInvalid/type')
    for bad_child,bad_parent in [(1,0),(0,1),(1,1)]:
        actual = port(tensor('f32',1))
        child = Region([actual])
        if bad_child:
            child.scope[1] = [['divisible',lit(1),2]]
        child.finish(child.params)
        parent = Region([] if bad_parent else [actual])
        parent.finish(parent.row('call',parent.params,[actual],children=[child]))
        if bad_child and bad_parent:
            reject_graph('bad-child-and-parent',parent,'ShapeMismatch/shape',5,'PortMismatch/count',
                         controls=['bad-child','bad-parent'])
        elif bad_child:
            reject_graph('bad-child',parent,'ShapeMismatch/shape')
        else:
            reject_graph('bad-parent',parent,'PortMismatch/count')
    p = port(['state',KEY],['state',['recurrent'],1])
    g = Region([p])
    key, = g.row('state_read',g.params,[kp])
    reject_graph('key-read-unchanged',g.finish([*g.params,key],[p,kp],[[0,0]],
                                             [['given']],[['never']]),'KeyReused/key')
    g = Region([fp,LOG])
    reject_graph('lost-log',g.finish(g.params[:1]),'TokenMisused/token')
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
                     [['given']],[['never']]),'StateMisused/state')
    fail('two-fresh',5,'ShapeMismatch/multiple length sources',
         submitted='call(prefix,k) -> i32[M], call(prefix,j) -> i32[M], M fresh')
    for key,delay,reset in [('key-reset',1,'start'),('key-delay',2,'never')]:
        p = port(['state',KEY],['state',['recurrent'],delay])
        g = Region([p])
        reject_graph(key,g.finish(g.params,[p],[[0,0]],[['given']],[[reset]]),'StateMisused/state')
    st = port(['state',['tuple',[['tuple',[['state',tensor('i32')]]]]]],['state',['recurrent'],1])
    g = Region([st])
    reject_graph('state-inside-tuple',g.finish(g.params,[st],[[0,0]],[['given']],[['never']]),
                 'Unsupported/operation')
    leaf = Region([fp])
    leaf.finish(leaf.params)
    for depth in range(2,66):
        g = Region([fp])
        leaf = g.finish(g.row('call',g.params,[fp],children=[leaf]))
        if depth>=64:
            files['depth'].append(dict(type='region',depth=depth,
                exchange=encode('exchange',exchange(leaf)).hex(),
                expected='accept' if depth==64 else 'LimitExceeded/nesting'))
    reject_graph('nesting',leaf,'LimitExceeded/nesting')
    for row in SPEC['inventory']['map']:
        if 'refused' in row:
            op = row.split(':')[0]
            fail('inventory-'+op,5,'Unsupported/operation',submitted=op+'@1')
    order_cases(files,fail)


def order_cases(files,fail):
    # At the named test boundary start with passing checks and change only
    # the indicated inputs. Keep the single-fault controls beside each pair.
    def stages(site,steps):
        keys = [f'control-{site}-{i}' for i in range(len(steps))]
        for i,(phase,answer,edit) in enumerate(steps):
            fail(keys[i],phase,answer,stage=site,defects=[edit])
            if i+1<len(steps):
                _,later,other = steps[i+1]
                fail(f'precedence-{site}-{i}',phase,answer,later,stage=site,
                     defects=[edit,other],controls=keys[i:i+2])

    def region(site,*steps):
        stages(site,[(5,answer,edit) for answer,edit in steps])

    shape,product = 'ShapeMismatch/shape','ProductTooLarge/i64'
    count,role = 'PortMismatch/count','PortMismatch/role'
    setting,dangling = 'SettingInvalid/type','Dangling/port'
    unsupported,element = 'Unsupported/operation','Unsupported/element type'
    state,unit,floor = 'StateMisused/state','UnitMismatch/unit','FloorMismatch/floor'
    axis,empty = 'AxisMissing/axis','ShapeMismatch/empty range'
    unbound,spelling = 'ShapeMismatch/unbound length','NotCanonical/spelling'
    divisor = (shape,'quotient(N,0)')
    overflow = (product,'scale(2^62,scale(4,N))')
    opened = (shape,'unbounded product(H,W) without conditioned equality')
    negative = (shape,'literal -1')
    unknown = (dangling,'length 7 with only N,H,W declared')
    stages('envelope',[(1,'LimitExceeded/exchange bytes','pad exchange to exchange_bytes+1'),
                       (1,'ProfileUnknown/profile','profile air-se/2'),
                       (1,'ProfileUnknown/schema','schema all zero'),
                       (2,'Malformed/short','no root field bytes')])
    stages('table',[(2,'NotCanonical/order','swap first two entries'),
                    (3,'DigestMismatch/entry','change last preimage literal from 2 to 3'),
                    (3,'Dangling/digest','remove first used parameter'),
                    (3,'Surplus/entry','add unused parameter at index 99')])
    stages('reader',[(3,'Surplus/entry','extra unused P'),
                     (4,'DefinitionInvalid/claim','wrong body promise size'),
                     (5,shape,'negative length in child'),(5,count,'parent missing operand'),
                     (6,'NotApproved/key','unapproved key_open wrapper'),
                     (7,'Unsupported/open program','program directly opens a Key')])
    stages('definition',[(4,'DefinitionInvalid/defaults','one default for no settings'),
                         (4,shape,'operand 0 axis quotient(N,0)'),
                         (4,product,'result 0 axes 2^32 by 2^32'),
                         (4,unbound,'no source for length M'),
                         (4,empty,'fresh Q has range 3..2'),
                         (4,shape,'constraint divisible(N,0)'),
                         (4,'DefinitionInvalid/rule','table reads absent slot 8')])
    stages('definition-table',[(4,'DefinitionInvalid/claim','first M has wrong promise size'),
                               (4,'DefinitionInvalid/form','second M has worker rule and region semantics')])
    stages('rights',[(6,'NotApproved/promise','first M has unapproved true promise'),
                     (6,'NotApproved/key','second M uses key_open without approval')])
    stages('program',[(7,unbound,'positions result length N has no program source'),
                      (7,'Unsupported/open program','root calls key_open')])
    region('port',(unsupported,'shaped in a region'),(role,'output parameter'),unknown,
           (floor,'i32 floor f32'),divisor,overflow,opened,negative)
    region('scope',unknown,(unbound,'fresh F in lower bound of open length'),divisor,overflow,
           opened,(shape,'literal limit -1'),(empty,'range 3..2'))
    region('constraint',(empty,'within(literal 1,3..2)'),(shape,'divisible(literal 3,2)'),
           (spelling,'conditioned(N,H,[]) without an open product'))
    region('premise',(shape,'premise divisible(N,0)'),(dangling,'outer right side length 99'))
    region('declarations',(empty,'declaration 0 range 3..2'),(dangling,'declaration 1 uses length 99'),
           (shape,'first constraint divisible(N,0)'),(product,'second constraint divisible(2^62*(4*N),2)'))
    region('entry',(shape,'first predicate divisible(N,0)'),(dangling,'second predicate divisible(length 99,2)'))
    region('region-fields',(role,'parameter 0 has output role'),(unsupported,'parameter 1 is shaped'),
           (empty,'scope declaration range 3..2'),(state,'incorrect State yield index'),
           (state,'start literal of wrong size'),(state,'reset zeros on a Key state'),
           (dangling,'entry divisible(length 99,2)'),(axis,'first row roll axis 9 on vector'),
           (count,'second row sub with one operand'),(shape,'yield f32[3] from f32[4]'),
           (state,'wrong State source at linked yield'))
    region('region',(state,'link is not the next State'),(state,'map with constant State'),
           ('KeyReused/key','map with constant Key'),('KeyReused/key','duplicate Key yield'),
           ('TokenMisused/token','scan with constant log token'),('TokenMisused/token','lost log token'),
           (element,'no common choice for two rows using E'),('LimitExceeded/nesting','level 65'),
           ('OrderMismatch/strict','absent strict chain'),('NotCanonical/numbering','first length is 1'))
    region('setting',(setting,'length slot supplied u8'),unknown,divisor,overflow,opened,negative,
           (setting,'instance on add'))
    region('row',(unsupported,'refused inventory operation'),(count,'extra setting'),
           (setting,'slot 0 wrong setting type'),(dangling,'slot 1 names length 99'),
           (setting,'instance forbidden'),('AxisRepeated/axes','axes 1 1 in slot 2'),
           (count,'extra child'),(count,'extra operand'),(count,'extra result'),
           (dangling,'operand 0 references port 99'),(role,'result 0 has input role'),
           (element,'bool operand outside numeric domain'),(element,'result f64 for f32 binding'),
           (unit,'operand unit kg instead of s'),(unit,'result unit m instead of s'),
           (floor,'operand floor f64 instead of f32'),(floor,'result floor f16 instead of f32'),
           (state,'State where tensor required'),(shape,'result rank 2 instead of 1'),
           (shape,'result axis 0 is 3 instead of 4'),(empty,'constraint range becomes 3..2'),
           (axis,'first need false with AxisMissing'),(product,'next expression 2^62 times 4'),
           (unbound,'no source for result length M'))
    region('switch',(unbound,'unused length M of child has no binding'),
           ('SwitchIndexOutside/index','const index 2 for two arms'))
    region('arms',(shape,'first arm result shape [3] for [4]'),(count,'second arm lacks a parameter'))
    for site in ('map','scan'):
        region(site,(setting,'zero sliced inputs or sequences'),(count,'operand group exceeds input count'),
               (axis,'first slice axis 1 on vector'),(shape,'second sliced length 3 instead of 2'),
               (axis,'stacked output lacks axis 1'),
               *([(shape,'carry length 3 becomes 4')] if site=='scan' else []),
               (count,'child has extra parameter'))
    region('while',(count,'two carries and one result'),(shape,'carry 0 changes rank'),
           (unit,'test yield has unit kg'),(shape,'test yield type i32'),(count,'body has extra yield'))
    region('state-read',(state,'first operand tensor'),(count,'extra result'),
           (shape,'part zero axis role changed'),(state,'part one replaced by a State'))
    region('state-out',(state,'first operand tensor'),(count,'extra operand'),
           (shape,'first part shape changed'),(state,'result tensor instead of State'))
    region('index',(axis,'scalar operand'),(shape,'unmatched result axis'))
    region('stack',(state,'second operand is a State'),(shape,'wrong length on new axis'))
    region('child',(count,'extra child parameter'),(count,'missing child yield'),
           (state,'parameter 0 State instead of tensor'),(shape,'yield 0 rank changes'),
           (empty,'declared range becomes 3..2'),(product,'entry overflows at substitution'),
           (shape,'assumption divisible(N,2) with N=3'))
    region('child-entry',(product,'premise product 2^32 by 2^32'),
           (empty,'second premise range becomes 3..2'),(shape,'outer comparison 2=3'))
    region('writer-rows',(shape,'first submitted row wrong result rank'),
           (count,'second submitted row lacks operand'))
    region('writer-children',(axis,'unused first child roll axis 9 on vector'),
           (shape,'unselected second child negative axis'),(count,'parent lacks operand'))
    # Distinct submitted fields keep the competing writer checks independent.
    edits = [('spelling',spelling,'unused child has closed add(literal 1,literal 2) as an axis'),
             ('duplicate','Duplicate/entry','root constraints equal(N,M) and equal(M,N)'),
             ('limit','LimitExceeded/count or length','second child has rank 257')]
    fail('writer-row',5,count,stage='writer',submitted=['first row sub with one operand'])
    fail('writer-limit-before-row',2,edits[2][1],count,stage='writer',
         submitted=['first row sub with one operand',edits[2][2]],controls=['writer-limit','writer-row'])
    for i,j in [(0,None),(1,None),(2,None),(0,1),(1,2)]:
        key,answer,edit = edits[i]
        if j is None:
            fail('writer-'+key,2,answer,stage='writer',submitted=[edit])
        else:
            other,later,second = edits[j]
            fail('writer-'+key+'-before-'+other,2,answer,later,stage='writer',
                 submitted=[edit,second],controls=['writer-'+key,'writer-'+other])


def stored(files,graphs,objects):
    def fail(key,answer,also=None,**data):
        rejected(files,'storage',*answer.split('/'),key,also=also,**data)

    answers = {'number':'Malformed/number','short':'Malformed/short','surplus':'Malformed/surplus',
               'flag':'Malformed/flag','limit':'LimitExceeded/limit','header':'Unsupported/header',
               'kind':'Unsupported/kind','missing':'Missing/object','object':'DigestMismatch/object',
               'root':'DigestMismatch/root'}
    for key in ('dictionary','cut','tree','order','strict','instance','meaning','summary'):
        answers[key] = 'NotCanonical/'+key
    for key in ('kind-link','port-link','zero-link','dangling-link','shared'):
        answers[key] = 'NotCanonical/link'
    answers['parameter-cut'] = 'NotCanonical/cut'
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
        fail('cycle-before-missing' if missing and cycle else ids[missing],
             'Cyclic/object' if cycle else 'Missing/object',stage='after ID validation',root='A',
             edges=[['A','B'],['A','C']]+([['B','A']] if cycle else []),
             nodes=['A','B']+([] if missing else ['C']),
             **(dict(also='Missing/object',controls=ids) if missing and cycle else {}))
    g = graphs['emit-first']
    for k in ('order','provenance','double','generation','parents'):
        s = Store()
        key = s.region(g)
        parent = s.manifest(key,g.root)
        parents = [parent,parent] if k=='parents' else [parent]
        rev = s.manifest(key,g.root,parents,2 if k=='generation' else 1,bad=k)
        objects.update(s.objects)
        fail('manifest-'+k,'NotCanonical/manifest',manifest=rev.hex(),objects=sorted(s.objects))
    for kind,first,second in [('profile','Unsupported/header','generation'),
                              ('order','NotCanonical/manifest','open')]:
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
            later = 'Missing/object' if second=='open' else 'NotCanonical/manifest'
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
            rejected(files,'air','ShapeMismatch','shape',error,5,
                     **(dict(also=answers['summary'],controls=['language','simple-summary'])
                        if len(edits)==2 else {}),**data)
        elif len(edits)==2:
            fail(error,answers['tree'],'ShapeMismatch/shape',controls=['simple-tree','language'],**data)
        else:
            fail('simple-'+error,answers[error],**data)
    for i in (4,5,7,8,9):
        s = Store()
        key = s.aux(i,b'')
        fail('aux-'+str(i),'Unsupported/kind',stage='record auxiliary',hex=s.objects[key.hex()][1])
