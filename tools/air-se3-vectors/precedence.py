"""Small check inputs in the order of air-se/3 §13.1.

The input is at the stated boundary. Collect *all* failed checks here so
the later failure can be verified even though a reader returns only one.
"""
from itertools import pairwise

from records import length, number
from rules import R
from wire import SPEC, encode


def pair(site, index, check, left, right, both):
    """Require the same two failures, in order, under independent replay."""
    key = f'precedence-{site}-{index}'
    a,b = f'control-{site}-{index}-a', f'control-{site}-{index}-b'
    first,second,combined = [list(check(v)) for v in (left,right,both)]
    assert len(first)==len(second)==1 and len(combined)==2, (key,first,second,combined)
    for (place,rule),(actual,outcome) in zip(first+second,combined):
        assert place==actual and rule is outcome, (key,first,second,combined)
    for name,fields,errors in [(a,left,first),(b,right,second),(key,both,combined)]:
        data = dict(stage=site,input=fields,defects=[place for place,_ in errors])
        if name==key:
            data['controls'] = [a,b]
        yield name,[rule for _,rule in errors],data


def literal(n):
    return ['literal',n]


N,H,W,F = map(length,range(4))
unknown = length(7)
divisor = ['quotient',N,0]
overflow = ['scale',2**62,['scale',4,N]]
opened = ['product',H,W]
negative = literal(-1)


def dimensions(dims, declaration=False):
    # In these fixtures N, H, W are open. F is fresh. The only arithmetic
    # is quotient, nested scales and an unbounded product.
    def walk(d):
        yield d
        for child in d[1:]:
            if isinstance(child,list):
                yield from walk(child)
    nodes = [v for d in dims for v in walk(d)]
    if any(d[0]=='length' and d[1]>=4 for d in nodes):
        yield 'length number',R.dangling
    if declaration and F in nodes:
        yield 'fresh bound',R.row_unbound
    if any(d[0]=='quotient' and d[2]<1 for d in nodes):
        yield 'divisor',R.shape
    if any(d[0]=='scale' and d[2][0]=='scale' and abs(d[1]*d[2][1])>=2**63 for d in nodes):
        yield 'product size',R.product
    if any(d[0]=='product' for d in nodes):
        yield 'open product',R.shape
    if any(d[0]=='literal' and d[1]<0 for d in dims):
        yield 'negative literal',R.shape


def scope_checks(v):
    low,high = v['range']
    yield from dimensions([low,high],True)
    if low[0]==high[0]=='literal' and low[1]>high[1]:
        yield 'range',R.use_empty


def constraint_checks(v):
    # The reader takes canonical set order, with premises before their owner.
    encoded = [encode('constraint',c) for c in v['constraints']]
    assert encoded==sorted(set(encoded))
    for c in v['constraints']:
        if c[0]=='within':
            x,(low,high) = c[1:]
            yield from scope_checks(dict(range=[low,high]))
            if x[0]=='literal' and not low[1]<=x[1]<=high[1]:
                yield 'literal membership',R.shape
        elif c[0]=='divisible':
            x,n = c[1:]
            yield from dimensions([x])
            if n<1:
                yield 'divisor',R.shape
            elif x[0]=='literal' and x[1]%n:
                yield 'literal divisibility',R.shape
        else:
            assert c[0]=='conditioned'
            a,b,premises = c[1:]
            assert encode('dim',a)<=encode('dim',b)
            yield from constraint_checks(dict(constraints=premises))
            yield from dimensions([a,b])
            if not premises and all(d[0]!='product' for d in (a,b)):
                yield 'empty premises',R.scope_spelling


def setting_checks(v):
    if v['operation']=='extent':
        primitive, = [p for p in SPEC['primitive'] if p['name']=='extent']
        assert len(primitive['settings'])==len(v['settings'])==1
    else:
        assert v['signature']==['length','length'] and len(v['settings'])==2
    for slot,(kind,value) in enumerate(v['settings']):
        if kind!='length':
            yield f'setting {slot} type',R.setting
        else:
            for place,rule in dimensions([value]):
                yield f'setting {slot} {place}',rule
    if v['instance'] is not None:
        yield 'instance',R.setting


def length_pairs():
    # Each bound is a separate dim of one declaration. The reader checks
    # both sides for each condition before moving to the next condition.
    for i,(a,b) in enumerate(pairwise([unknown,F,divisor,overflow,opened,negative])):
        yield from pair('scope',i,scope_checks,dict(range=[N,a]),dict(range=[b,N]),
                        dict(range=[b,a]))
    def bounds(a,b):
        return dict(range=[literal(a),literal(b)])
    yield from pair('scope',5,scope_checks,bounds(-1,2),bounds(3,2),bounds(3,-1))

    def within(arg,high):
        return dict(constraints=[['within',arg,[literal(3),literal(high)]]])
    yield from pair('constraint',0,constraint_checks,within(N,2),within(literal(1),4),
                    within(literal(1),2))

    def ordered(site,i,a,b):
        values = sorted([a,b],key=lambda c:encode('constraint',c))
        yield from pair(site,i,constraint_checks,dict(constraints=values[:1]),
                        dict(constraints=values[1:]),dict(constraints=values))
    false = ['divisible',literal(3),2]
    yield from ordered('constraint',1,false,['conditioned',N,H,[]])
    yield from ordered('constraint',2,false,['within',N,[literal(3),literal(2)]])
    yield from ordered('entry',0,['divisible',N,0],['divisible',unknown,2])
    yield from ordered('declarations',2,['divisible',N,0],['divisible',overflow,2])
    def premise(n,x):
        return dict(constraints=[['conditioned',N,x,[['divisible',N,n]]]])
    yield from pair('premise',0,constraint_checks,premise(0,H),premise(2,unknown),premise(0,unknown))

    # A single setting cannot have two tags, or two distinct outer forms.
    # Use numbered slots at the typed setting boundary, then the registered
    # single-slot primitive for the separate instance check.
    def slots(a,b):
        return dict(operation='fixture',signature=['length','length'],settings=[a,b],instance=None)
    ok = ['length',N]
    changes = [number('u8',1)]+[['length',d] for d in (unknown,divisor,overflow,opened,negative)]
    for i,(a,b) in enumerate(pairwise(changes)):
        yield from pair('setting',i,setting_checks,slots(a,ok),slots(ok,b),slots(a,b))
    def extent(dim,instance=None):
        return dict(operation='extent',settings=[['length',dim]],instance=instance)
    yield from pair('setting',5,setting_checks,extent(negative),extent(N,0),extent(negative,0))


def loop_checks(v):
    axis = v['axis']
    sliced = v.get('sliced',v.get('sequences'))
    carries = v.get('carries',0)
    operands = v['operands']
    if sliced==0:
        yield 'zero group',R.setting
    if carries+sliced>len(operands) or carries>len(v['results']):
        yield 'group count',R.count
    slices = operands[carries:carries+sliced]
    assert slices==v['slices']
    for label,shapes in [('slice',slices),('stacked',v['results'][carries:])]:
        for i,shape in enumerate(shapes):
            if axis>=len(shape):
                yield f'{label} {i} axis',R.axis
            elif slices and shape[axis]!=slices[0][axis]:
                yield f'{label} {i} length',R.shape
    for i,(a,b) in enumerate(zip(operands[:carries],v['results'][:carries])):
        if a!=b:
            yield f'carry {i}',R.shape
    if len(operands)!=v['child_parameters']:
        yield 'child arity',R.count


def loop_pairs(site):
    scan = site=='scan'
    def row(*edits):
        inputs = [[1,2],[1,2],[1,2]]
        if 'missing' in edits:
            inputs[1] = [1]
        if 'length' in edits:
            inputs[2] = [1,3]
        outputs = [[1] if 'stacked' in edits else [1,2]]
        count = 0 if 'zero' in edits else 3
        if scan:
            inputs.insert(0,[3])
            outputs.insert(0,[4] if 'carry' in edits else [3])
            carries = 5 if 'excess-carries' in edits else 1
            group = dict(carries=carries,sequences=count)
        else:
            carries = 0
            group = dict(sliced=count)
        if 'excess' in edits and count:
            group['sequences' if scan else 'sliced'] += 1
        return dict(operation=site,axis=1,operands=inputs,results=outputs,
                    slices=inputs[carries:carries+count],
                    child_parameters=len(inputs)+int('child' in edits),**group)

    # For map, zero sliced inputs cannot exceed the operand count. A
    # missing stacked axis remains observable without a first slice.
    pairs = [('zero','excess-carries' if scan else 'stacked'),('excess','missing'),
             ('missing','length'),('length','stacked')]
    pairs += [('stacked','carry'),('carry','child')] if scan else [('stacked','child')]
    for i,(a,b) in enumerate(pairs):
        yield from pair(site,i,loop_checks,row(a),row(b),row(a,b))


# The remaining inputs are local comparisons at the indicated check, not
# bytes of a whole program. Each column names the exact field, its passing
# value, a change and the condition that is checked at that location.
def comparisons(site, columns, fixed=None):
    baseline = {place:good for place,good,_,_ in columns}
    assert len(baseline)==len(columns)

    if fixed:
        baseline.update(fixed)
    if site=='row':
        baseline['operand 0 domain'] = ['f32']

    # These are expectations only. The independent replay in audit_doubles
    # evaluates the final inputs, including fields left at their defaults.
    for i,(left,right) in enumerate(pairwise(columns)):
        ids = [f'control-{site}-{i}-{side}' for side in ('a','b')]
        for name,edits in [(ids[0],[left]),(ids[1],[right]),(f'precedence-{site}-{i}',[left,right])]:
            data = dict(stage=site,input=baseline|{e[0]:e[2] for e in edits},
                        defects=[e[0] for e in edits])
            if len(edits)==2:
                data['controls'] = ids
            yield name,[e[3] for e in edits],data


def cases():
    yield from length_pairs()
    for site in ('map','scan'):
        yield from loop_pairs(site)

    # Envelope, table and phases §13.1. Distinct entries at each table site.
    limit = SPEC['limit']['exchange_bytes']
    yield from comparisons('envelope',[
        ('exchange byte count',limit,limit+1,R.exchange_size),
        ('profile','air-se/3','air-se/2',R.profile),
        ('schema digest','current','00'*32,R.schema),
        ('root field bytes left of 32',32,0,R.short)])
    yield from comparisons('table',[
        ('first two parameter indices in digest order',[0,1],[1,0],R.order),
        ('last preimage literal at digest of 2',2,3,R.entry_digest),
        ('references to absent parameter 3',0,1,R.missing_digest),
        ('unreachable parameter indices',[],[99],R.surplus)])
    yield from comparisons('reader',[
        ('unreachable parameter indices',[],[99],R.surplus),
        ('promise entries for two choices',2,1,R.claim),
        ('child parameter 0 length',1,-1,R.shape),
        ('parent call operands required 1',1,0,R.count),
        ('key_open wrapper approval',True,False,R.key_right),
        ('direct key_open rows in program',0,1,R.open_program)])
    yield from comparisons('definition',[
        ('defaults for zero settings',0,1,R.defaults),
        ('operand 0 axis 0 divisor',1,0,R.signature_shape),
        ('result 0 shape',[2,2],[2**32,2**32],R.signature_product),
        ('sources for M',1,0,R.signature_unbound),
        ('fresh Q range',[1,2],[3,2],R.signature_empty),
        ('constraint divisible N divisor',2,0,R.signature_shape),
        ('table local index with one local',0,8,R.rule)])
    yield from comparisons('definition-table',[
        ('M[0] promise entries for one choice',1,2,R.claim),
        ('M[1] rule for region semantics','match','worker',R.form)])
    yield from comparisons('rights',[
        ('M[0] promise approval',True,False,R.promise_right),
        ('M[1] key_open approval',True,False,R.key_right)])
    yield from comparisons('program',[
        ('sources of positions result N',1,0,R.program_unbound),
        ('direct key_open rows',0,1,R.open_program)])

    yield from comparisons('port',[
        ('parameter constructor','tensor','shaped',R.operation),
        ('parameter role','value','output',R.role),
        ('axis 0 length number of 3',0,7,R.dangling),
        ('i32 floor',None,'f32',R.floor),
        ('axis 1 quotient divisor',1,0,R.shape),
        ('axis 2 scale factors',[2,4],[2**62,4],R.product),
        ('axis 3 without conditioned equality',H,opened,R.shape),
        ('axis 4 literal',1,-1,R.shape)])
    yield from comparisons('declarations',[
        ('declaration 0 range',[1,2],[3,2],R.use_empty),
        ('declaration 1 lower length number of 2',0,99,R.dangling),
        ('first constraint divisible N divisor',2,0,R.shape)])
    yield from comparisons('region-fields',[
        ('parameter 0 role','value','output',R.role),
        ('parameter 1 constructor','tensor','shaped',R.operation),
        ('scope declaration 0 range',[1,2],[3,2],R.use_empty),
        ('state 0 yield index of 3',1,99,R.state),
        ('state 0 i32 scalar start byte count',4,3,R.state),
        ('state 1 Key reset','never','zeros',R.state),
        ('entry length number of 1',0,99,R.dangling),
        ('row 0 roll axis on vector',0,9,R.axis),
        ('row 1 sub operands',2,1,R.count),
        ('yield 0 length from f32[4]',4,3,R.shape),
        ('state 0 source at linked yield',0,1,R.state)])
    yield from comparisons('region',[
        ('state 0 source at linked yield',0,1,R.state),
        ('map 0 constant type','i32','State',R.state),
        ('map 1 constant type','i32','Key',R.key),
        ('uses of Key parameter 2',1,2,R.key),
        ('scan 2 constant type','i32','log token',R.token),
        ('uses of token parameter 3',1,0,R.token),
        ('element choices left',1,0,R.element),
        ('level',64,65,R.nesting),
        ('strict links for one stopping row',1,0,R.strict),
        ('first length number',0,1,R.numbering)])

    # Row steps 1–12. Slots belong to a fixture signature with three
    # settings, two operands, two results and no children. A missing or
    # extra item never occupies the location of another defect.
    yield from comparisons('row',[
        ('operation','fixture','sample',R.operation),
        ('settings required 3',3,4,R.count),
        ('slot 0 required length','length','u8',R.setting),
        ('slot 1 length number of 3',0,99,R.dangling),
        ('instance without children',None,0,R.setting),
        ('slot 2 axes',[0,1],[1,1],R.repeated_axis),
        ('children required 0',0,1,R.count),
        ('operands required 2',2,3,R.count),
        ('results required 2',2,3,R.count),
        ('operand 0 reference port of 1',0,99,R.dangling),
        ('result 0 role','value','input',R.role),
        ('operand 0 numeric element','f32','bf16',R.element),
        ('result 0 bound to f32','f32','f64',R.element),
        ('operand 1 unit required s','s','kg',R.unit),
        ('result 1 unit required s','s','m',R.unit),
        ('operand 0 floor required f32','f32','f64',R.floor),
        ('result 0 floor required f32','f32','f16',R.floor),
        ('operand 1 constructor','tensor','State',R.state),
        ('result 1 required rank 1',1,2,R.shape),
        ('result 1 axis 0 required 4',4,3,R.shape),
        ('constraint range after substitution',[1,2],[3,2],R.use_empty),
        ('need 0 axis on vector',0,1,R.axis),
        ('next expression factors',[2,4],[2**32,2**32],R.product),
        ('result M source count',1,0,R.row_unbound)])
    yield from comparisons('switch',[
        ('child length M bindings',1,0,R.row_unbound),
        ('const index of two arms',1,2,R.outside)])
    yield from comparisons('arms',[
        ('arm 0 result length required 4',4,3,R.shape),
        ('arm 1 parameters required 1',1,0,R.count)])
    yield from comparisons('while',[
        ('results for two carries',2,1,R.count),
        ('carry 0 result rank required 1',1,2,R.shape),
        ('test yield unit',None,'kg',R.unit),
        ('test yield element','bool','i32',R.shape),
        ('body yields for two carries',2,3,R.count)])
    yield from comparisons('state-read',[
        ('first operand constructor','State','tensor',R.state),
        ('operands required 1',1,2,R.count),
        ('part 0 required axis role time','time','batch',R.shape),
        ('part 1 constructor','tensor','State',R.state)])
    yield from comparisons('state-out',[
        ('first operand constructor','State','tensor',R.state),
        ('results required 1',1,2,R.count),
        ('part 0 required length 1',1,2,R.shape),
        ('result constructor','State','tensor',R.state)])
    yield from comparisons('index',[
        ('operand rank required 2',2,0,R.axis),
        ('result rank required 1',1,2,R.shape)])
    yield from comparisons('stack',[
        ('operand 1 constructor','tensor','State',R.state),
        ('new axis length for two operands',2,3,R.shape)])
    yield from comparisons('child',[
        ('parameters required 2',2,3,R.count),
        ('yields required 2',2,1,R.count),
        ('parameter 0 constructor','tensor','State',R.state),
        ('yield 0 rank required 1',1,2,R.shape),
        ('declared range after substitution',[1,2],[3,2],R.use_empty),
        ('entry factors after substitution',[1,1],[2**32,2**32],R.product),
        ('N for constraint divisible by 2',2,3,R.shape)])
    yield from comparisons('child-entry',[
        ('premise 0 product factors',[1,1],[2**32,2**32],R.product),
        ('premise 1 range after substitution',[1,2],[3,2],R.use_empty)],
        fixed={'outer comparison sides':[2,2]})
    # The conditioned case above checks an empty premise (§13.1). To
    # expose a false comparison as well, use membership itself (§5.2).
    def within(x,n):
        return dict(constraint=['within',N,[literal(3),H]],bindings=[x,n])
    def membership(v):
        x,n = v['bindings']
        if n<3:
            yield 'range after substitution',R.use_empty
        if x is not None and (x<3 or x>n):
            yield 'membership after substitution',R.shape
    yield from pair('child-entry',1,membership,within(None,2),within(1,4),within(1,2))
    yield from comparisons('writer-rows',[
        ('submitted row 0 required result rank 1',1,2,R.shape),
        ('submitted row 1 sub operands',2,1,R.count)])
    yield from comparisons('writer-children',[
        ('unused child 0 roll axis on vector',0,9,R.axis),
        ('unselected child 1 axis literal',1,-1,R.shape),
        ('parent operands required 2',2,1,R.count)])
    yield from writer_cases()


def writer_checks(fields):
    axis = fields['child0_axis']
    if axis[0]=='add' and all(x[0]=='literal' for x in axis[1:]):
        yield 'spelling',R.spelling
    entries = {tuple(sorted(encode('dim',x) for x in c[1:])) for c in fields['equal']}
    if len(entries)<len(fields['equal']):
        yield 'duplicate',R.duplicate
    if fields['child1_rank']>SPEC['limit']['axes']:
        yield 'limit',R.count_limit
    if fields['sub_operands']!=2:
        yield 'row',R.count


def writer_cases():
    check = writer_checks
    # §13.1 writer. The writer orders equal sides before detecting duplicates.
    good = dict(child0_axis=literal(3),equal=[['equal',N,H]],child1_rank=1,sub_operands=2)
    edits = [dict(child0_axis=['add',literal(1),literal(2)]),
             dict(equal=[['equal',N,H],['equal',H,N]]),dict(child1_rank=257),dict(sub_operands=1)]
    for change in edits:
        fields = good|change
        (place,rule), = check(fields)
        yield 'writer-'+place,[rule],dict(stage='writer',input=fields,defects=[place])
    for a,b in pairwise(edits):
        fields = good|a|b
        (first,x),(second,y) = check(fields)
        assert list(check(good|a))==[(first,x)] and list(check(good|b))==[(second,y)]
        yield 'writer-'+first+'-before-'+second,[x,y],dict(stage='writer',input=fields,
            defects=[first,second],controls=['writer-'+first,'writer-'+second])


def graph_checks(nodes,edges,root,storage):
    # §13.1 table validates all references before cycles. Storage §15
    # instead opens objects depth first in reference order.
    active,done = set(),set()

    def visit(node):
        if node in active:
            yield R.object_cycle if storage else R.cycle
        elif node not in nodes:
            if storage:
                yield R.missing_object
        elif node not in done:
            active.add(node)
            for start,end in edges:
                if start==node:
                    yield from visit(end)
            active.remove(node)
            done.add(node)

    if not storage and any(end not in nodes for _,end in edges):
        yield R.missing_digest
    yield from visit(root)
    if not storage and set(nodes)-done:
        yield R.surplus
