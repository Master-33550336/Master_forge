"""Admission and run oracles. No fresh or opaque fixture registers an operation."""
from copy import deepcopy
from itertools import permutations, product

from records import (DTYPES, SCHEMA, builtin, identity, length, number, port, same,
                     signature, tensor)
from wire import digest, encode, hexed


def scenarios(files):
    def case(family, test, expected, **details):
        files['scenarios'].append(dict(family=family,test=test,expected=expected,**details))

    def g(row, test, expected, **details):
        case('G2-'+str(row),test,expected,**details)

    unbound = 'ShapeMismatch/unbound length'
    multiple = 'ShapeMismatch/multiple length sources'
    empty = 'ShapeMismatch/empty range'
    shape = 'ShapeMismatch/shape'
    for x,y in [(3,3),(0,0),(3,4),('N','M')]:
        answer = 'checked equality, bit 1' if x=='N' else list(range(x)) if x==y else shape
        g(1,'positions from x axis 1',answer,x=[2,x],y=[y],source=['operand',0,[1]])
    for actual,out in [('default',4),(0,0),('absent required','SettingInvalid/type')]:
        g(2,'extent, default 4 unless required',out,actual=actual,source=['setting',0])
    for k in (0,2,3,'circular'):
        g(3,'positions from result',unbound if k=='circular' else list(range(k)),
          declared=k,source=['result',0,[0]])
    for k,live in product((-1,0,2,3,4),(True,False)):
        g(4,'prefix', [8,5,3][:k] if 0<=k<=3 else 'ShapeMismatch at producer before allocation',
          x=[8,5,3],k=k,range=[0,3],live=live,bit=1)
    g(4,'prefix twice with k=2','distinct binders, runtime input changes no M, D or R')
    for op,site in product(('positions(K)','extent(K)','prefix without range','prefix without guard',
                            'source depends on later result'),('unused','untaken arm','child')):
        g(5,op,unbound,site=site)
    for setting in [3,4]:
        g(6,'operand and setting both provide N',multiple,operand=3,setting=setting)
    g(6,'only operand provides N, equality to setting','accept',operand=3,setting=3)
    for what in ('rename','role','binding kind','selector','fresh range'):
        g(7,what,'same identity' if what=='rename' else 'different identity',
          reload='preserve equality references and guard sites')
    g(7,'projection differs','refuse')
    for thread in [False,True]:
        for order in (['guard'],['overflow','guard'],['guard','overflow']):
            g(8,'competing faults','IntegerOverflow' if order[0]=='overflow' else 'ShapeMismatch',
              order=['event A',*order,'event B'],committed=['A'],replay=['A'],key=thread)
    g(8,'untaken arm','no guard')
    g(8,'consume threaded Key again','KeyReused/key')
    g(9,'square f32[2,3]',6,sources=[])
    g(9,'roll f32[2,3,4] axis 1',[2,3,4],sources=[],strides=[12,4,1])
    for form in (2,3):
        g(9,'unused positions(K)',unbound,form=form)
    g(10,'unused prefix in map','fault at lane 1',ks=[2,-1,1],limit=3)
    for place in ['lane','scan round','both cond arms']:
        g(10,'export prefix length',multiple,place=place)
    g(10,'call prefix',[8,5],k=2,x=[8,5,3])
    g(10,'only unused reader','guard retained or definition refused')
    g(11,'positions M with input f32[N]',unbound,mode='program')
    g(11,'positions M with input f32[N]',[0,1,2],mode='child',declared=3)
    for order,live in product(permutations(['N',2,3]),(True,False)):
        g(12,'one length in three results',shape,order=list(order),live=live)
    for decl in (['M','M'],[3,3],['M',3],[3,'M'],['M','Q']):
        for k in (3,2):
            g(12,'return one fresh positions vector twice',
              'ShapeMismatch at call' if k==2 and 3 in decl else [list(range(k))]*2,
              declared=decl,k=k,sources=1,admission='accept')
    g(12,'one fresh vector with lengths 2 and 3',shape)
    g(12,'two independent fresh producers for M',multiple)
    for low,high,k,out in [(3,2,None,empty),(2,2,2,'accept'),(2,2,1,'ShapeMismatch at producer'),
                            (2,'N=1',None,empty)]:
        g(12,'fresh range',out,low=low,high=high,k=k)
    for place in ('direct','stored'):
        for order in (['invalid','invalid','valid','second-invalid'],
                      ['second-invalid','valid','invalid','invalid'],
                      ['valid','second-invalid','invalid']):
            case('reader','shared cast child in one reader',
                 ['accept' if s=='valid' else 'refuse' for s in order],
                 mode=place,requests=order,invalid='repeat result i32, f64',valid='repeat result i32, i32')
    for first in (0,1):
        for mid in ([],[3]):
            case('reader','same stored root with untaken child range 2..N',
                 [empty,*(['accept'] if mid else []),empty],N=[first,*mid,1-first])
    case('reader','genuine self call','Cyclic/digest')
    for k in ['i32','i64','u32','u64']:
        for i in ([-1,0,1,2] if k[0]=='i' else [0,1,2]):
            bad = i<0 or i>=2
            case('switch','two branches','SwitchIndexOutside' if bad else i,
                 dtype=k,index=i,visited=[] if bad else [i],prefix=['event A'],
                 literal='SwitchIndexOutside/index' if bad else 'accept')
    for a,b in product(('none','time','batch'),repeat=2):
        ty = tensor('f32',length(0),length(0))
        ty[2][0][1],ty[2][1][1] = [a],[b]
        param = [SCHEMA,0,port(ty)]
        files['roles'].append(dict(axes=[a,b],value=param,hex=encode('parameter',param).hex(),
                                   digest=identity('parameter',param)))
    for op,x,out in [('cast@1',1.5,'NotExact'),('cast@2',-0.5,0),('cast@2',-0.6,'NotExact'),
                     ('cast@2',2**64-2048,2**64-2048),('cast@2',2**64,'NotExact')]:
        case('cast',op,out,operand=x,target='u64')
    for k in [1,-1]:
        case('scalar','negated roll shift to u32','IntegerOverflow before body' if k>0 else [3,0,1,2],
             shift=k,operand=[0,1,2,3],bit=int(k>0))
    for test,expected in [
        ('map[1,0] zero lanes, child checked integer add','bit 1, empty result, no fault'),
        ('scan reverse axis 1, shape [2,3], identity lane','visits 2,1,0 and output in input order'),
        ('while maximum 2, test true','LoopBoundExceeded before third body'),
        ('quot(-7,3)',-3),('mod(-7,3)',2),('mod(1,0)','DivisorNotPositive'),
        ('where(NaN,1,2)',1),('reduce_max([-0,+0])','+0'),('reduce_max([])','EmptyAxis'),
        ('reduce_sum([],start=9)',9),('index([1],1)','IndexOutside'),
        ('opaque worker reports its fault','OpaqueFault'),('event A, guard fails, event B','only A commits'),
        ('split count 0','refuse'),('split count 65537','LimitExceeded'),
        ('cond passthrough child forced strict by its sibling','can_stop 0, strict 1'),
        ('one row add(E,E) and unused sqrt(E), E floats','DefinitionInvalid/binders'),
        ('identity and unused sqrt(E), E floats','accept'),
        ('identity and unused sqrt(E), E includes i32','DefinitionInvalid/binders'),
        ('unobserved private operation in untaken program arm','Unsupported/open program'),
        ('input dimension N and entry divisible(N,2), N=3','ShapeMismatch before first row'),
        ('assume divisible(N,2) at program root, N=3','no check at root'),
        ('length-only open product without conditioned equality',shape),
        ('D vs H*W with conditioned(D,H*W,[])','accept, checked equality remains'),
        ('shapes [N,2] and [M,3] for where',shape),
        ('negative exponent or negative bit index','DefinitionInvalid/rule'),
        ('stride([2],1)','DefinitionInvalid/rule'),
        ('emit two rounds, local r shadows outer 9',[0,1]),
        ('one body called with repeat lengths 1 and 2','refuse'),
        ('old profile opened by new reader','ProfileUnknown/profile'),
        ('optional unknown metadata','retain bytes or original read-only'),
        ('file scale 0 or nonfinite','refuse'),('nonfinite decoded weight','refuse'),
        ('codebook index outside K','IndexOutside'),('group difference inexact in F','NotExact'),
        ('digits with twos and base 3','SettingInvalid'),
        ('unused object in store','accept'),('unused object in proof list','refuse'),
        ('learning write','off')]:
        case('rules',test,expected)
    for t in ['digits.base','group_dequantize.group']:
        for k in [2**63-1,2**63]:
            case('weight-setting',t,'within setting bounds' if k<2**63 else 'SettingInvalid/type',
                 bits=number('u64',k))
    for a,b in product(['f64','i32'],repeat=2):
        case('binders','convert [Out,In] declaration',int((a,b)==('f64','i32')),
             first_use=['In','Out'],choice=[a,b],promises=[1,0,1,1],
             transposed='NotApproved/promise',wrong_numbering='DefinitionInvalid/binders')
    for k,where in product(DTYPES[:13],('direct','used','unused','shared child')):
        case('binders','domain f64 and i32','accept' if k in ('f64','i32') else 'Unsupported/element type',
             dtype=k,lengths=[0,1,3],site=where)
    for a,b in product(DTYPES[:13],repeat=2):
        case('rotate_left','unused result',['u32'] if (a,b)==('u32','i64') else [],
             operands=[a,b],try_results=DTYPES[:13])
    for answer in ('value','absent','detached','unsupported','refused'):
        case('side','revision address',answer,condition={'value':'exists and allowed','absent':'never present',
             'detached':'edited away','unsupported':'unknown kind','refused':'no right'}[answer])
    case('side','two matching sites','refused, name both sites')
    opaque(files)


def opaque(files):
    blobs = [b'type checker',b'ABI',b'implementation']
    code = [hexed(digest(b)) for b in blobs]
    v = deepcopy(same().value)
    v[2] = 'opaque_fixture'
    p = port(tensor('f32'))
    v[4] = signature([p],[p])
    v[6:11] = [['worker',code[0]],['opaque'],[[['named','foreign']],False,False,['none'],['none']],
               ['observes'],['opaque']]
    v[13] = ['opaque',code[1],code[2]]
    v[16] = [[['code'],d] for d in code]
    for error in ('none','reordered','duplicate','missing'):
        item = deepcopy(v)
        deps = item[16]
        if error=='reordered':
            deps.reverse()
        if error=='duplicate':
            deps.append(deps[0])
        if error=='missing':
            deps.pop()
        files['opaque'].append(dict(id=error,value=item,code=[b.hex() for b in blobs],
            hex=encode('meaning',item).hex(),digest=identity('meaning',item),
            dependencies='accept' if error=='none' else 'DefinitionInvalid/dependencies',
            registered=False))


def semantic_pairs(files,gs):
    """Single-field changes at the hash boundary, including fixture-only meanings."""
    def compare(name,typ,base,path,first,second):
        inputs = []
        for replacement in (first,second):
            record = deepcopy(base)
            dest = record
            for key in path[:-1]:
                dest = dest[key]
            dest[path[-1]] = replacement
            inputs.append(record)
        hashes = [identity(typ,x) for x in inputs]
        assert hashes[0]!=hashes[1]
        files['pairs'].append(dict(id=name,domain=typ,inputs=inputs,path=path,digests=hashes,
                                   mode='identity',answer='digest must differ'))

    p = port(tensor('f32'))
    const = [SCHEMA,builtin('const').m,[p],[[['literal','0x00000000']],None],[],[]]
    compare('signed-zero','node',const,[3,0,0,1],'0x00000000','0x00000080')
    compare('NaN-payload','node',const,[3,0,0,1],'0x0100c07f','0x0200c07f')
    compare('formal-input-index','parameter',[SCHEMA,0,p],[1],0,1)
    compare('role-floor','parameter',[SCHEMA,0,p],[2,0,1,1],['f16'],['bf16'])
    compare('untied-slot','parameter',[SCHEMA,0,port(p[0],['parameter',0,0])],[2,1,1],0,1)
    compare('state-reset','region',gs['state-zeros'].value,[5,0],['start'],['never'])
    cond = next(r for r in gs['emit-first'].rows if r.op.value[2]=='cond')
    compare('second-child','node',cond.value,[4,1],cond.value[4][1],cond.value[4][0])
    compare('fault-order','meaning',builtin('cast').value,[12,1],
            [['NotExact'],['IntegerOverflow']],[['IntegerOverflow'],['NotExact']])
    compare('source-selector','meaning',same().value,[4,4,0,0],['operand',0,[0]],['result',0,[0]])
    from records import roll
    compare('source-maximum','meaning',roll().value,[4,3,1,3],8388607,8388606)
    fresh = ['fresh',['builtin','prefix',[0,1],[['literal',0],length(0)],
                      ['within_range'],['ShapeMismatch'],0]]
    sig = signature([port(tensor('i32',length(0))),port(tensor('i64'))],
                    [port(tensor('i32',length(1)))],lengths=[[['operand',0,[0]]],[fresh]])
    fixture = deepcopy(same().value)
    fixture[2],fixture[4] = 'prefix',sig
    fixture[6] = fixture[13] = ['builtin','mf.test/prefix@1']
    fixture[16] = []
    compare('fresh-range','meaning',fixture,[4,4,1,0,1,3,0],['literal',0],['literal',1])
    compare('fresh-site','meaning',fixture,[4,4,1,0,1,6],0,1)
    compare('threshold-equality','meaning',same().value,[4,5],
            [['equal',length(0),['literal',3]]],[['equal',length(0),['literal',4]]])
    extent = deepcopy(builtin('extent').value)
    compare('default','meaning',extent,[5,0],['default',['length',['literal',4]]],
            ['default',['length',['literal',0]]])
