"""Independent admission examples for §§5.8, 6.6.1 and 13.1.

These are inputs and expected results for isolated checks. No proof search or
registration takes place here. Use the schema's expression trees throughout.
"""
from itertools import product

from records import REGISTERED, expression
from rules import R
from wire import SPEC

S = SPEC['limit']['proof_steps']
MAX = 2**63-1
MIN = -2**63
OK = 'accept'


def i(n):
    return ['int',n]


def ints(*values):
    return ['list',['int'],list(map(i,values))]


def size(n):
    return ['count',['range',n]]


def eq(x,y):
    return ['equal',x,y]


def choose(test,yes,no):
    return ['choose',test,yes,no]


TRUE = eq(i(0),i(0))
FALSE = eq(i(0),i(1))
A,B = ['setting',0],['setting',1]
X = ['local',0]
LONG = size(i(257))


def boundaries(emit):
    # A single reached let, followed by its fitting control. Use concrete
    # setting inputs here, including lists which have no signature bounds.
    def bits(field,start,count):
        return ['bits',i(field),i(start),i(count)]
    def digit(extent,step):
        return ['digit',i(extent),i(step)]
    def power(base,exponent):
        return ['power',i(base),i(exponent)]

    cases = [
        ('setting',R.setting_overflow,A,A),
        ('item',R.item_overflow,A,A),
        ('range',R.negative_range,['range',i(-1)],['range',i(0)]),
        ('at-low',R.bad_index,['at',ints(7),i(-1)],['at',ints(7),i(0)]),
        ('at-high',R.bad_index,['at',ints(7),i(1)],['at',ints(7),i(0)]),
        ('stride',R.bad_stride,['stride',ints(2),i(1)],['stride',ints(2),i(0)]),
        ('find',R.not_found,['find',ints(),i(1)],['find',ints(1,1),i(1)]),
        ('add',R.add_overflow,['add',i(MAX),i(1)],['add',i(MAX),i(0)]),
        ('sub',R.sub_overflow,['sub',i(MIN),i(1)],['sub',i(MIN),i(0)]),
        ('mod-zero',R.bad_divisor,['mod',i(1),i(0)],['mod',i(-1),i(2)]),
        ('mod-negative',R.bad_divisor,['mod',i(1),i(-1)],['mod',i(-1),i(2)]),
        ('exponent',R.negative_exponent,power(1,-1),power(1,MAX)),
        ('power',R.power_overflow,power(2,63),power(-2,63)),
        ('bits-negative-field',R.negative_field,bits(-1,0,1),bits(0,0,1)),
        ('bits-negative-start',R.negative_start,bits(1,-1,1),bits(1,0,1)),
        ('bits-negative-count',R.negative_count,bits(1,0,-1),bits(1,0,0)),
        ('bits-start',R.bit_start,bits(1,64,1),bits(1,63,1)),
        ('bits-empty',R.bit_start,bits(1,64,0),bits(1,63,0)),
        ('bits-count',R.bit_count,bits(1,63,2),bits(1,63,1)),
        ('bits-wide',R.bit_count,bits(1,0,65),bits(1,0,64)),
        ('bits-child-mod',R.bad_divisor,['bits',i(1),i(64),['mod',i(1),i(0)]],bits(63,1,1)),
        ('bits-child-add',R.add_overflow,['bits',i(1),i(63),['add',i(MAX),i(1)]],bits(63,2,1)),
        ('bits-first',R.negative_field,bits(-1,-1,-1),bits(0,0,0)),
        ('bits-second',R.negative_start,bits(1,-1,-1),bits(1,0,0)),
        ('extent',R.negative_extent,digit(-1,0),digit(0,0)),
        ('step',R.negative_step,digit(0,-1),digit(1,0)),
        ('digit-first',R.negative_extent,digit(-1,-1),digit(0,0)),
        ('digit-child',R.bad_divisor,['digit',i(-1),['mod',i(1),i(0)]],digit(1,0)),
        ('list',R.definition_limit,LONG,size(i(256))),
    ]
    for key,error,bad,good in cases:
        def settings(v):
            if key=='setting':
                return dict(settings=[['number','u64',v]])
            if key=='item':
                return dict(settings=[['numbers','u64',[0,v]]])
            return {}
        args = settings(MAX+1)
        emit(key,'let',error,expr=bad,**args)
        result = dict(value=1) if key.startswith('bits-child-') else {}
        emit(key+'-ok','let',OK,expr=good,**settings(MAX),**result)
        # count(each(...)) has type int even for a list or digit body.
        wrapped = ['count',['each',ints(0),bad]]
        for site in ('repeat','emit','reduction'):
            emit(key+'-'+site,site,error,expr=wrapped,**args)
        emit(key+'-skip','let',OK,expr=choose(TRUE,i(1),wrapped),**args)
        emit(key+'-stop','let',OK,need=FALSE,expr=bad,**args)
        emit(key+'-empty','let',OK,expr=['each',ints(),bad],**args)
        # Both orders against a distinct failure, using the same settings.
        other = 'add' if error==R.bad_divisor else 'mod-zero'
        for first,second in ((key,other),(other,key)):
            answer = next(r for k,r,_,_ in cases if k==first)
            emit(key+'-pair-'+first,'ordered lets',answer,order=[first,second],**args)

    for site,error,bad,good in [('gives',R.negative_axis,ints(-1),ints(0)),
                                ('reduction',R.negative_reduction,i(-1),i(0))]:
        args = dict(declared=[0]) if site=='gives' else {}
        emit(site,site,error,expr=bad,**args)
        emit(site+'-ok',site,OK,expr=good,**args)
        emit(site+'-skip',site,OK,expr=choose(TRUE,good,bad),**args)
        emit(site+'-stop',site,OK,expr=bad,need=FALSE,**args)
        emit(site+'-empty',site,OK,expr=choose(eq(['count',['each',ints(),bad]],i(0)),
                                              good,bad),**args)
    emit('permutation','let',OK,expr=['permutation',ints(0,0)],value=False)
    emit('scalar','scalar',OK,dtype='i32',expr=i(2**31),fault='IntegerOverflow')
    emit('slot','syntax and slots',R.rule,lets=[LONG],wrong_slot=1,
         expr=['local',1],available=1)


def selections(emit):
    # First split belongs only to the selected item (§6.6.1).
    ba,ab = ['list',['bool'],[B,A]],['list',['bool'],[A,B]]
    def term(x):
        return choose(x,choose(A,i(0),LONG),i(1))
    def loop(items):
        return ['each',items,term(X)]
    forms = {
        'ba':loop(ba),
        'ba-at':['each',['range',i(2)],term(['at',ba,X])],
        'ba-map':loop(['each',ba,X]),
        'ba-keep':loop(['keep',ba,TRUE]),
        'ba-nested':loop(['at',['list',['list',['bool']],[ba,ab]],i(0)]),
        'ba-index':['list',['int'],[term(['at',ba,choose(eq(A,A),i(0),i(1))]),term(A)]],
        'ab':loop(ab),
    }
    for key,items in forms.items():
        reverse = key=='ab'
        emit(key,'repeat',R.definition_limit if reverse else R.signature_count,
             expr=['product',items],booleans=['a','b'],body_data=1,
             splits=['a','b'] if reverse else ['b','a'],
             witness=[0,1] if reverse else [1,0],place='range' if reverse else 'repeat')
        for a,b in product(range(2),repeat=2):
            # On a fixed assignment a true entry gives either zero (a)
            # or a reached range(257). All false entries give one.
            answer = R.signature_count if a else R.definition_limit if b else OK
            emit(f'{key}-{a}{b}','repeat',answer,expr=['product',items],
                 booleans=['a','b'],fixed=[a,b],body_data=1,
                 place='repeat' if a else 'range' if b else None)

    def at(h,n):
        return ['and',eq(A,i(h)),eq(B,i(n))]
    hn = dict(lengths=['H','N'],bounds=[[0,3],[0,3]],constraint='within(N,1..H+1)',
              let=choose(at(1,2),LONG,i(1)),source=[2],extent=2,step=choose(at(2,1),i(2),i(1)))
    emit('hn','rule',R.rule,**hn,splits=['N'],replays=[[2,2],[2,1]],witness=[2,1],place='view')
    for h,n in product(range(4),repeat=2):
        admitted = 1<=n<=h+1
        too_long = admitted and h==1 and n==2
        bad_view = admitted and h==2 and n==1
        emit(f'hn-{h}{n}','rule',R.definition_limit if too_long else R.rule if bad_view else OK,
             **hn,fixed=[h,n],admitted=admitted,place='range' if too_long else 'view' if bad_view else None)
    emit('hn-short','isolated meter',R.proof_limit,subject='hn',remaining='witness cost minus one')
    for tail in (True,False):
        suffix = '-decided' if tail else '-unknown'
        emit('premise'+suffix,'constraint truth',True if tail else 'unknown',
             lengths=['H','N'],bounds=hn['bounds'],sides=[0,1],
             premises=[hn['constraint']]+(['equal(0,1)'] if tail else []))
        emit('pair'+suffix,'comparison',False if tail else 'unknown',bounds=[[0,3]],
             expr=eq(['list',['int'],[A]+([i(1)] if tail else [])],
                     ints(0,0) if tail else ints(0)))


def views(emit):
    for key,axes,groups,answer in [
        ('zero',[0],[[[0,MAX]]],OK),('scalar',[],[],OK),('empty-source',[0],[],R.rule),
        ('repeat',[1],[[[3,0]]],OK),('fit',[4],[[[2,1],[2,2]]],OK),
        ('equal',[3],[[[2,1],[2,2]]],R.rule),('wide',[3],[[[3,MAX]]],R.rule)]:
        emit('view-'+key,'view',answer,source=axes,groups=groups)
    for high in (1,2):
        emit('step-'+str(high),'view',OK if high==1 else R.rule,
             source=[2],extent=2,step=A,settings=[['u8',0,high]],use=[0])
    bit = dict(booleans=['a'],step=i(1))
    extent = choose(A,i(2),i(1))
    emit('correlated','view',OK,**bit,source=[extent],extent=extent)
    for reached in (True,False):
        for guard in ('need','premise'):
            # Implication to unequal sides excludes a=true iff the premise holds.
            args = (dict(need=TRUE if reached else ['not',A]) if guard=='need' else
                    dict(constraint='conditioned(0,1,[equal(N,1)])' if reached else
                         'conditioned(0,1,[equal(N,2)])',lengths=['N'],bounds=[[1,2]]))
            test = A if guard=='need' else eq(A,i(2))
            emit(guard+'-'+str(int(reached)),'view',R.rule if reached else OK,
                 source=[2],extent=2,step=choose(test,i(2),i(1)),
                 **({'booleans':['a']} if guard=='need' else {}),**args)
    for key,premise,error in [
        ('range','within(N,3..N)',R.use_empty),('range-fit','within(N,2..N)',None),
        ('scale',f'divisible(scale({2**62},N),1)',R.product),
        ('scale-fit','divisible(scale(2,N),1)',None)]:
        args = dict(lengths=['N'],constraint=f'conditioned(N,N,[equal(N,0),{premise}])',
                    source=[2],extent=2,step=choose(eq(A,i(2)),i(2),i(1)))
        emit('constraint-'+key,'rule',OK if error else R.rule,**args)
        if error:
            emit('use-'+key,'row',error,step=11,fixed=[2],constraint=args['constraint'])
    for name in ('core.tensor/reshape@1','core.key/rng_split@1'):
        key = name.split('/')[1].split('@')[0]
        emit(key+'-rename','definition',OK,base=name,rename=True,reuse=True)
        emit(key+'-changed','definition',R.rule,base=name,rename=True,reuse=False,
             step=i(2),place='view',**(dict(source=[2],declared=[2],bad=['dependencies','claim'])
                                      if key=='reshape' else dict(children=1,opened_shape=[2])))
    emit('last-round','view',R.rule,repeat=i(2),emit_count=i(2),source=[2],
         extent=2,step=['add',X,i(1)],place='round 1')
    emit('uncounted','view',OK,emit_count=None,source=[2],extent=2,step=i(1))
    emit('uncounted-local','view',R.rule,emit_count=None,source=[2],extent=2,step=X)


def arity(emit):
    cap = SPEC['limit']['results']
    for n in (1,cap,0,-1,cap+1):
        emit('count-'+str(n),'arity',OK if 1<=n<=cap else R.signature_count,
             repeat=i(n),emit_count=i(n),body_data=1)
    u8 = dict(settings=[['u8',1,2]])
    emit('last-setting','arity',R.signature_count,**u8,repeat=A,emit_count=i(1),body_data=1)
    emit('counted-two','arity',R.signature_count,repeat=i(2),emit_count=i(2),body_data=2)
    emit('uncounted-one','arity',R.signature_count,repeat=i(2),emit_count=None,body_data=1)
    for base in (254,255):
        count = size(['add',i(base),A])
        for site in ('both','repeat','emit'):
            emit(f'count-{base}-{site}','count expression',OK if base==254 else R.definition_limit,
                 **u8,site=site,expr=count)
    for low in (0,1):
        emit('lazy-'+str(low),'let',OK if low==0 else R.definition_limit,**u8,
             expr=['or',['less',i(low),['add',A,i(0)]],eq(LONG,i(0))])
    for high in (2,3):
        emit('reduce-'+str(high),'reduction',OK if high==2 else R.definition_limit,
             **u8,need=['less',A,i(high)],expr=size(['add',i(255),A]))
    emit('reduce-loop','reduction',OK,base='core.tensor/reduce_sum@1',source=[3,4],
         axes=[1],declared=[3],expr=expression('product(each(setting(0),at(shape(0),local(0))))'),
         value=4)
    for n in (0,1,cap,cap+1,2**32,2**32+1):
        answer = R.setting if n>2**32 else OK if 1<=n<=cap else R.count
        emit('split-'+str(n),'row',answer,base='core.key/rng_split@1',requested=n,
             declared=n if answer==OK else 1,step=3 if n>2**32 else 5)

    d,t,s = 'data','named(log)','strict'
    for key,signature,yields,answer in [
        ('one',[d,d],[d],R.signature_count),('strict',[d,d],[d,s],R.signature_count),
        ('two',[d,d],[d,d],OK),('named',[d,d],[d,t],R.signature_count),
        ('named-strict',[d,d],[d,t,s],R.signature_count),
        ('reverse',[d,t],[d,d],R.signature_count),('channel',[d,t],[d,t],OK)]:
        emit('fixed-'+key,'arity',answer,signature=signature,yields=yields)
    for fault in ('dependencies','body row','missing digest'):
        emit('fixed-'+fault.replace(' ','-'),'definition',R.missing_digest if fault=='missing digest'
             else R.signature_count,signature=[d,d],yields=[d],bad=fault)
    for key,answer in [('token',R.token),('strict',R.strict)]:
        emit('region-'+key,'region',answer,signature=[d,t],yields=[d,t],arity=OK,
             bad='broken chain' if key=='token' else 'missing required strict port')

    count = choose(['less',A,i(1)],i(1),i(2))
    both = dict(lengths=['N'],repeat=count,emit_count=count,body_data=1)
    emit('length-count','arity',OK,**both)
    for n in (0,1):
        emit('closed-'+str(n),'row',OK,**both,step=5,fixed=[n],declared=n+1)
    for key,repeat,emitted,answer,place in [
        ('repeat',count,None,R.open_count,'repeat'),('emit',None,count,R.open_count,'emit'),
        ('both',count,count,R.open_count,'repeat'),('bounded',count,count,R.open_count,'repeat'),
        ('zero',i(0),count,R.count,'repeat'),('long',LONG,count,R.rule_limit,'repeat')]:
        emit('open-'+key,'row',answer,step=5,place=place,repeat=repeat,emit_count=emitted,
             lengths=['N'],lower=int(key=='bounded'),dangling_operand=True)
    emit('open-unregistered','row',R.operation,step=1,**both,registered=False)


def products(emit):
    # The ports fit even for R=0. Check the first offending product of
    # the published width test, before the empty view can be reached.
    for fits in (False,True):
        suffix = '-ok' if fits else ''
        p,c = 2**60-2*fits,2**59-fits
        g,width = 2**60-fits,MAX-7*fits
        for op,inputs,settings,cols,values in [
            ('bits',[[0,p]],[16,False],c,[8*p,16*c]),
            ('digits',[[0,g]],[2,8,False,False],width,[(g-1)*8,g*8]),
            ('group_dequantize',[[0,width],[0,g],[0,g]],[8],width,[(g-1)*8,g*8]),
            ('codebook',[[1,1,1,8],[0,g,1]],[],width,[(g-1)*8,g*8]),
            ('codebook_scaled',[[1,1,1,8],[0,g,1],[0]],[],width,[(g-1)*8,g*8])]:
            name = 'core.weights/'+op+'@1'
            emit('weight-'+op+suffix,'row',OK if fits else R.product,base=name,
                 meaning=REGISTERED[name],reuse=True,step=11,operands=inputs,
                 settings=settings,declared=[0,cols],products=values,
                 place=None if fits else 'first product' if op=='bits' else 'second product')
        x,y = 2**62,1 if fits else 4
        for expr in (['product',ints(x,y,0)],['mul',i(x),i(y)],['stride',ints(1,x,y),i(0)]):
            emit('product-'+expr[0]+suffix,'row',OK if fits else R.product,step=11,expr=expr)
            if not fits:
                exponent = ['power',i(1),i(-1)]
                emit(expr[0]+'-before','ordered expressions',OK,lets=[expr,exponent])
                emit(expr[0]+'-after','ordered expressions',R.negative_exponent,lets=[exponent,expr])
    emit('product-count','row',R.product,step=5,repeat=['mul',i(2**62),i(4)])
    emit('port-product','signature',R.signature_product,source=[2**62,4,0])
    emit('view-product','row',R.product,step=11,source=[0],groups=[[[0,1],[2**62,1],[4,1]]])


def meters(emit):
    for n,cost,answer in [(1,3,OK),(0,4,R.signature_count)]:
        key = 'literal-'+str(n)
        emit(key,'count proof',answer,repeat=i(n),body_data=1,events=cost)
        for cache,budget in product(('cold','verified'),(cost-1,cost)):
            emit(f'{key}-{cache}-{budget}','local meter',
                 answer if budget==cost else 'undecided within budget',
                 subject=key,cache=cache,budget=budget)
        for remaining in (cost-1,cost):
            emit(f'{key}-official-{remaining}','official meter',
                 answer if remaining==cost else R.proof_limit,subject=key,start=S-remaining)
    for mode,n,remaining in product(('partial','replay'),(2,3,6),(1,2)):
        short = n!=2 and remaining==1
        emit(f'within-{mode}-{n}-{remaining}','membership',R.proof_limit if short else n==3,
             mode=mode,N=n,low=3,high=5,start=S-remaining,pairs=1 if n==2 or short else 2,
             place='upper' if short else None)
    for high in (5,None):
        emit('mixed-'+str(high),'membership','unknown',N=[2,4],low=3,high=high,
             pairs=1+int(high is not None),split='lower')
        emit('empty-'+str(high),'range emptiness',False,low=3,high=high,pairs=int(high is not None))
    for result in ('success','failure','exhaustion'):
        emit('continuation-'+result,'local continuation',R.proof_limit,start=S,budget=S+1,
             continuation=result,note='passes with a larger budget' if result=='success' else None)
    for change in ('M byte','schema digest','reader version','traversal order',
                   'truncated','wrong answer','absent'):
        emit('cache-'+change.replace(' ','-'),'cache',R.signature_count,
             subject='literal-0',change=change,rebuild=True,events=4)
    emit('cache-earlier','cache',R.missing_digest,subject='literal-0',
         change='missing body link',cache='verified')


def trees(emit):
    def tree(op,n,offset=0):
        if n==1:
            return ['setting',offset]
        return [op,tree(op,n//2,offset),tree(op,n//2,offset+n//2)]
    p = tree('and',64)
    for key,test in [('and',p),('contradiction',['and',p,['not',p]])]:
        for step in (1,2):
            emit(f'{key}-{step}','view',R.rule if key=='and' and step==2 else OK,
                 boolean_count=64,source=[2],extent=2,step=choose(test,i(step),i(1)))
    for key,expr,answer in [('zero',choose(p,i(0),i(1)),R.signature_count),
                            ('mismatch',choose(p,i(2),i(1)),R.signature_count),
                            ('long',choose(p,LONG,i(1)),R.definition_limit),
                            ('skipped',choose(['and',p,['not',p]],LONG,i(1)),OK)]:
        emit('and-'+key,'repeat',answer,boolean_count=64,expr=expr,body_data=1)
    # A balanced equality stays unknown until every slot is fixed.
    # One entry at a leaf, otherwise entry, replay, split and both subtrees.
    for n in (1,2,4,8,64):
        emit('tree-'+str(n),'repeat',OK if n<64 else R.proof_limit,boolean_count=n,
             expr=choose(tree('equal',n),i(1),i(1)),body_data=1,full_leaves=2**n,
             full_case_entries=2**(n+1)-1)


def domains(emit):
    emit('limited','definition',R.proof_limit,base='mf.test/limited@1',limit=S,reuse=False)
    for n,answer in [(6,OK),(5,R.shape),(4,R.axis)]:
        emit('limited-'+str(n),'row',answer,base='mf.test/limited@1',step=11,
             operands=[[n]],declared=[n],dtype='f32')
    for key,expr,answer in [
        ('lazy',choose(A,i(1),i(0)),OK),
        ('exponent',['power',i(1),i(-1)],R.negative_exponent),
        ('index',['at',ints(7),i(1)],R.bad_index),
        ('zero-product',['product',ints(2**62,4,0)],OK)]:
        for value in (0,1):
            emit(f'small-{key}-{value}','let',answer if value else OK,
                 booleans=['a'],fixed=[value],expr=choose(A,expr,i(1)))
    emit('need-false','definition',OK,need=FALSE,fault='EmptyAxis',source=[1])
    emit('empty-shape','definition',OK,source=[0])
    emit('empty-binders','signature',R.binders,elements=[])
    emit('empty-range','signature',R.signature_empty,lengths=['N'],bounds=[[2,1]])
    for empty in (True,False):
        emit('domain-empty' if empty else 'domain-one','signature domain',R.empty_domain if empty else OK,
             lengths=['N'],constraints=['equal(N,1)']+(['equal(N,2)'] if empty else []))
    emit('domain-short','isolated meter',R.proof_limit,subject='domain-empty',
         remaining='domain cost minus one')
    for key,answer,defect in [
        ('missing',R.missing_digest,dict(missing='body digest')),
        ('surplus',R.surplus,dict(extra='unreferenced meaning')),
        ('slot',R.rule,dict(expr=['local',0],available=0)),
        ('view',R.rule,dict(source=[2],extent=2,step=i(2))),
        ('dependencies',R.dependencies,dict(omit='direct body dependency')),
        ('row',R.rule_limit,dict(step=11,rule_visits=SPEC['limit']['rule_visits']+1)),
        ('rights',R.key_right,dict(base='core.key/rng_split@1',rename=True,check='direct rights'))]:
        emit('first-'+key,'precedence',answer,**defect)
    for first,second,answer in [('missing','slot',R.missing_digest),('surplus','view',R.surplus),
                                ('slot','view',R.rule),('view','dependencies',R.rule),
                                ('view','row',R.rule),('row','rights',R.rule_limit)]:
        emit(first+'-then-'+second,'precedence',answer,order=['first-'+first,'first-'+second])


def proofs(case):
    def emit(key,test,answer,**details):
        case('proof',test,answer,id=key,**details)
    for group in (boundaries,selections,views,arity,products,meters,trees,domains):
        group(emit)
