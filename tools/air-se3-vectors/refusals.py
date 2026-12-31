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

    def wire(case,typ,data,answer,also=None):
        fail(case,2,answer,also,type=typ,hex=data.hex())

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
    fail('cycle',3,'Cyclic/digest',stage='after digest validation',edges=[['M','R'],['R','D'],['D','M']])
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
    wire('set-both','set(u64, axes)',frame(map(u64,[2,1,1])),'Duplicate/entry','NotCanonical/order')
    wire('tag-before-count','dim',b'\xff'*4+u64(8),'Malformed/tag','Malformed/short')
    wire('limit-before-short','list(u8, axes)',u64(257),'LimitExceeded/count or length','Malformed/short')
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
    simple = deepcopy(same().value)
    simple[2] = 'copy_fixture'
    def modified(*edits):
        rec = deepcopy(simple)
        for path,v in edits:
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
    for i,j in [(0,1),(1,2),(2,6),(6,7),(7,8),(8,3),(3,4),(4,5)]:
        a,b = definitions[i],definitions[j]
        reject_graph('definition-'+a[0]+'-before-'+b[0],modified(a[2],b[2]),a[1],4,b[1])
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
    child = Region([port(tensor('f32',-1))])
    child.finish(child.params)
    parent = Region([])
    reject_graph('bad-child-and-parent',parent.finish(parent.row('call',[],[fp],children=[child])),
                 'ShapeMismatch/shape',5,'PortMismatch/count')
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
    for _ in range(64):
        g = Region([fp])
        leaf = g.finish(g.row('call',g.params,[fp],children=[leaf]))
    reject_graph('nesting',leaf,'LimitExceeded/nesting')
    for row in SPEC['inventory']['map']:
        if 'refused' in row:
            op = row.split(':')[0]
            fail('inventory-'+op,5,'Unsupported/operation',submitted=op+'@1')
    order_cases(files,fail)


def order_cases(files,fail):
    # Adjacent checks at each site. The stage names the test harness entry point.
    orders = {
        'envelope':[(1,'ProfileUnknown/profile','profile air-se/2'),
                    (1,'ProfileUnknown/schema','schema all zero'),(2,'Malformed/short','no root field bytes')],
        'table':[(2,'NotCanonical/order','swap first two entries'),(3,'DigestMismatch/entry','alter last preimage text'),
                 (3,'Dangling/digest','remove first used parameter'),(3,'Surplus/entry','add an unread parameter')],
        'port':[(5,'Unsupported/operation','shaped in a region'),(5,'PortMismatch/role','output parameter'),
                (5,'Dangling/port','undeclared length 4'),(5,'FloorMismatch/floor','i32 floor f32'),
                (5,'ShapeMismatch/shape','quotient(N,0)'),(5,'ProductTooLarge/i64','axes 2^32 by 2^32')],
        'row':[(5,'Unsupported/operation','inventory sample'),(5,'PortMismatch/count','extra setting'),
               (5,'SettingInvalid/type','wrong setting type'),(5,'AxisRepeated/axes','axes 1 1'),
               (5,'PortMismatch/count','extra operand'),(5,'Dangling/port','reference port 99'),
               (5,'PortMismatch/role','result role input'),(5,'Unsupported/element type','bool for add'),
               (5,'UnitMismatch/unit','different operand units'),(5,'FloorMismatch/floor','different float floors'),
               (5,'ShapeMismatch/shape','incompatible ranks'),(5,'AxisMissing/axis','roll axis 9 on rank one')],
        'region':[(5,'StateMisused/state','missing state link'),(5,'KeyReused/key','duplicate Key yield'),
                  (5,'TokenMisused/token','duplicate log yield'),(5,'Unsupported/element type','no admitted choice'),
                  (5,'LimitExceeded/nesting','level 65'),(5,'OrderMismatch/strict','absent strict chain'),
                  (5,'NotCanonical/numbering','first length is 1')],
        'reader':[(3,'Surplus/entry','extra unused P'),(4,'DefinitionInvalid/claim','wrong body promise size'),
                  (5,'ShapeMismatch/shape','negative length in child'),(5,'PortMismatch/count','parent missing operand'),
                  (6,'NotApproved/key','unapproved wrapper'),(7,'Unsupported/open program','program opens a Key')],
        'scope':[(5,'Dangling/port','length 5 undeclared'),(5,'ShapeMismatch/unbound length','fresh length in entry'),
                 (5,'ShapeMismatch/shape','zero divisor'),(5,'ProductTooLarge/i64','overflow in second side'),
                 (5,'ShapeMismatch/shape','negative bound'),(5,'ShapeMismatch/empty range','3..2')],
    }
    for site,steps in orders.items():
        for i,(a,b) in enumerate(zip(steps,steps[1:])):
            fail(f'precedence-{site}-{i}',a[0],a[1],b[1],stage=site,defects=[a[2],b[2]])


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
    def mutation(key,second=None):
        edits = {key,second}
        base = 'chain-300-7' if 'shared' in edits else 'emit-first'
        graph = graphs[base]
        s = Store(edits)
        h = s.region(graph)
        objects.update(s.objects)
        data = dict(stored=h.hex(),base=base,objects=sorted(s.objects),
                    root=hexed(bytes(32)) if 'root' in edits else graph.root)
        if 'missing' in edits:
            data['objects'].remove(s.profile.hex())
        if 'object' in edits:
            data['replace'] = {s.profile.hex():'00'}
        fail(key+('-before-'+second if second else ''),answers[key],answers.get(second),**data)
    for key in answers:
        mutation(key)
    for a,b in [('object','kind'),('header','short'),('surplus','missing'),('missing','kind'),
                ('dictionary','flag'),('instance','flag'),('flag','strict'),('strict','port-link'),
                ('kind-link','order'),('order','cut'),('parameter-cut','cut'),('cut','summary'),
                ('tree','summary'),('summary','root')]:
        mutation(a,b)
    fail('recursive-object','Cyclic/object',stage='after ID validation',edges=[['A','B'],['B','A']])
    for k in ('order','provenance','double','generation','parents'):
        s = Store()
        g = graphs['emit-first']
        key = s.region(g)
        parent = s.manifest(key,g.root)
        parents = [parent,parent] if k=='parents' else [parent]
        rev = s.manifest(key,g.root,parents,2 if k=='generation' else 1,bad=k)
        objects.update(s.objects)
        fail('manifest-'+k,'NotCanonical/manifest',manifest=rev.hex(),objects=sorted(s.objects))
    for i in (4,5,7,8,9):
        s = Store()
        key = s.aux(i,b'')
        fail('aux-'+str(i),'Unsupported/kind',stage='record auxiliary',hex=s.objects[key.hex()][1])
