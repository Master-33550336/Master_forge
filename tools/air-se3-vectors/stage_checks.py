"""Evaluate local comparison inputs, without consulting the edits or expected answers."""
from math import prod
from verify import R
from schema_data import SPEC
from audit_stages import dimensions


def too_large(factors):
    assert len(factors)==2 and all(type(x) is int and 0<=x<2**63 for x in factors)
    return prod(max(abs(n),1) for n in factors)>=2**63


def empty(bounds):
    assert len(bounds)==2 and all(type(x) is int and -2**63<=x<2**63 for x in bounds)
    return bounds[0]>bounds[1]


def child_entry(v):
    # §5.2 and §13.1. Keep checking after a refusal so suppressed checks
    # can be exercised. An open X need not make membership false.
    if 'constraint' in v:
        assert set(v)=={'constraint','bindings'} and len(v['bindings'])==2
        kind,x,(lo,hi) = v['constraint']
        assert kind=='within' and x[0]==hi[0]=='length' and lo[0]=='literal'
        value = v['bindings'][x[1]]
        lower,upper = lo[1],v['bindings'][hi[1]]
        if lower>upper:
            yield 'range after substitution',R.use_empty
        if value is not None and not lower<=value<=upper:
            yield 'membership after substitution',R.shape
    else:
        assert set(v)=={'premise 0 product factors','premise 1 range after substitution',
                        'outer comparison sides'}
        factors = v['premise 0 product factors']
        bounds = v['premise 1 range after substitution']
        left,right = v['outer comparison sides']
        if too_large(factors):
            yield 'premise 0 product factors',R.product
        if empty(bounds):
            yield 'premise 1 range after substitution',R.use_empty
        # Premises are product == 1 and within(1, bounds). A false
        # premise makes the conditioned equality true even for 2 != 3.
        if prod(factors)==1 and bounds[0]<=1<=bounds[1] and left!=right:
            yield 'outer comparison sides',R.shape


def local_checks(site,v):
    # Each test reads fields at its own check boundary. Reference order
    # and port validity precede the checks that consume their answers.
    failures = []
    checked = set()
    private_roles = {'value','buffer','decay','rule_state'}
    parameter_roles = private_roles | {'input','parameter'}
    unsupported = {'shaped','tuple','opaque','term','set','distribution'}

    def constructor(t):
        assert t in unsupported or t=='tensor'
        return t in unsupported

    def state_in_tensor(t):
        assert t in ('tensor','State')
        return t=='State'

    def test(key,rule,predicate):
        checked.add(key)
        value = v[key]
        if type(value) is int and not ('literal' in key or key=='child parameter 0 length'):
            assert 0<=value<2**64
        if predicate(value):
            failures.append((key,rule))

    def require(key,rule,expected):
        test(key,rule,lambda actual: actual!=expected)

    if site=='envelope':
        test('exchange byte count',R.exchange_size,lambda n:n>SPEC['limit']['exchange_bytes'])
        require('profile',R.profile,'air-se/3')
        require('schema digest',R.schema,'current')
        test('root field bytes left of 32',R.short,lambda n:n<32)
    elif site=='table':
        test('first two parameter indices in digest order',R.order,lambda xs:xs!=sorted(xs))
        require('last preimage literal at digest of 2',R.entry_digest,2)
        test('references to absent parameter 3',R.missing_digest,bool)
        test('unreachable parameter indices',R.surplus,bool)
    elif site=='reader':
        test('unreachable parameter indices',R.surplus,bool)
        require('promise entries for two choices',R.claim,2)
        test('child parameter 0 length',R.shape,lambda n:n<0)
        require('parent call operands required 1',R.count,1)
        require('key_open wrapper approval',R.key_right,True)
        test('direct key_open rows in program',R.open_program,bool)
    elif site=='definition':
        test('defaults for zero settings',R.defaults,bool)
        test('operand 0 axis 0 divisor',R.signature_shape,lambda n:n<1)
        test('result 0 shape',R.signature_product,too_large)
        test('sources for M',R.signature_unbound,lambda n:n==0)
        test('sources for M',R.signature_multiple,lambda n:n>1)
        test('fresh Q range',R.signature_shape,lambda pair:min(pair)<0)
        test('fresh Q range',R.signature_empty,empty)
        test('constraint divisible N divisor',R.signature_shape,lambda n:n<1)
        test('table local index with one local',R.rule,lambda n:n>=1)
    elif site=='definition-table':
        require('M[0] promise entries for one choice',R.claim,1)
        test('M[1] rule for region semantics',R.form,lambda rule:rule not in ('match','elementwise','table'))
    elif site=='rights':
        require('M[0] promise approval',R.promise_right,True)
        require('M[1] key_open approval',R.key_right,True)
    elif site=='program':
        test('sources of positions result N',R.program_unbound,lambda n:n==0)
        test('direct key_open rows',R.open_program,bool)
    elif site=='port':
        key = 'axis 3 without conditioned equality'
        checked.add(key)
        expression = dict(dimensions([v[key]],limit=3))
        def axis_error(label):
            if label in expression:
                failures.append((key,expression[label]))
        axis_error('spelling')
        test('parameter constructor',R.operation,constructor)
        test('parameter role',R.role,lambda r:r not in parameter_roles)
        test('axis 0 length number of 3',R.dangling,lambda i:i>=3)
        axis_error('length number')
        require('i32 floor',R.floor,None)
        test('axis 1 quotient divisor',R.shape,lambda n:n<1)
        axis_error('divisor')
        test('axis 2 scale factors',R.product,too_large)
        axis_error('product size')
        axis_error('open product')
        axis_error('negative literal')
        test('axis 4 literal',R.shape,lambda n:n<0)
    elif site=='declarations':
        test('declaration 0 range',R.shape,lambda pair:min(pair)<0)
        test('declaration 0 range',R.use_empty,empty)
        test('declaration 1 lower length number of 2',R.dangling,lambda n:n>=2)
        test('first constraint divisible N divisor',R.shape,lambda n:n<1)
    elif site=='region-fields':
        test('parameter 0 role',R.role,lambda r:r not in parameter_roles)
        test('parameter 1 constructor',R.operation,constructor)
        test('scope declaration 0 range',R.shape,lambda pair:min(pair)<0)
        test('scope declaration 0 range',R.use_empty,empty)
        test('state 0 yield index of 3',R.state,lambda n:n>=3)
        require('state 0 i32 scalar start byte count',R.state,4)
        require('state 1 Key reset',R.state,'never')
        test('entry length number of 1',R.dangling,lambda n:n>=1)
        test('row 0 roll axis on vector',R.axis,lambda i:i>=1)
        require('row 1 sub operands',R.count,2)
        require('yield 0 length from f32[4]',R.shape,4)
        require('state 0 source at linked yield',R.state,0)
    elif site=='region':
        require('state 0 source at linked yield',R.state,0)
        constants = ['map 0 constant type','map 1 constant type','scan 2 constant type']
        for t,rule in [('State',R.state),('Key',R.key),('log token',R.token)]:
            for key in constants:
                assert v[key] in ('i32','State','Key','log token')
                test(key,rule,lambda value:value==t)
            if t=='Key':
                test('uses of Key parameter 2',R.key,lambda n:n>1)
        require('uses of token parameter 3',R.token,1)
        test('element choices left',R.element,lambda n:n==0)
        test('level',R.nesting,lambda n:n>SPEC['limit']['region_depth'])
        require('strict links for one stopping row',R.strict,1)
        require('first length number',R.numbering,0)
    elif site=='row':
        # §4.2, §9.1. Validate the producer's precision independently,
        # before any of the consumer's row checks. Result 0 is bound
        # separately to f32, not to the element of operand 0.
        floats = {'f64','f32','bf16','f16','f8e4m3','f8e5m2'}
        checked.add('operand 0 domain')
        assert v['operand 0 domain']==['f32']
        element = v['operand 0 numeric element']
        floor = v['operand 0 floor required f32']
        if floor is not None and (element not in floats or floor not in floats):
            return [('producer precision',R.floor)]
        require('operation',R.operation,'fixture')
        require('settings required 3',R.count,3)
        require('slot 0 required length',R.setting,'length')
        test('slot 1 length number of 3',R.dangling,lambda i:i>=3)
        require('instance without children',R.setting,None)
        test('slot 2 axes',R.repeated_axis,lambda a:len(a)!=len(set(a)))
        require('children required 0',R.count,0)
        require('operands required 2',R.count,2)
        require('results required 2',R.count,2)
        test('operand 0 reference port of 1',R.dangling,lambda i:i>=1)
        test('result 0 role',R.role,lambda role:role not in private_roles)
        result = v['result 0 bound to f32']
        result_floor = v['result 0 floor required f32']
        if result_floor is not None and (result not in floats or result_floor not in floats):
            failures.append(('result precision',R.floor))
        test('operand 0 numeric element',R.element,lambda t:t not in v['operand 0 domain'])
        require('result 0 bound to f32',R.element,'f32')
        require('operand 1 unit required s',R.unit,'s')
        require('result 1 unit required s',R.unit,'s')
        require('operand 0 floor required f32',R.floor,'f32')
        require('result 0 floor required f32',R.floor,'f32')
        test('operand 1 constructor',R.state,state_in_tensor)
        require('result 1 required rank 1',R.shape,1)
        require('result 1 axis 0 required 4',R.shape,4)
        test('constraint range after substitution',R.use_empty,empty)
        test('need 0 axis on vector',R.axis,lambda i:i>=1)
        test('next expression factors',R.product,too_large)
        test('result M source count',R.row_unbound,lambda n:n==0)
        test('result M source count',R.row_multiple,lambda n:n>1)
    elif site=='switch':
        test('child length M bindings',R.row_unbound,lambda n:n==0)
        test('child length M bindings',R.row_multiple,lambda n:n>1)
        test('const index of two arms',R.outside,lambda n:not 0<=n<2)
    elif site=='arms':
        require('arm 0 result length required 4',R.shape,4)
        require('arm 1 parameters required 1',R.count,1)
    elif site=='while':
        require('results for two carries',R.count,2)
        require('carry 0 result rank required 1',R.shape,1)
        require('test yield unit',R.unit,None)
        require('test yield element',R.shape,'bool')
        require('body yields for two carries',R.count,2)
    elif site=='state-read':
        require('first operand constructor',R.state,'State')
        require('operands required 1',R.count,1)
        require('part 0 required axis role time',R.shape,'time')
        test('part 1 constructor',R.state,state_in_tensor)
    elif site=='state-out':
        require('first operand constructor',R.state,'State')
        require('results required 1',R.count,1)
        require('part 0 required length 1',R.shape,1)
        require('result constructor',R.state,'State')
    elif site=='index':
        test('operand rank required 2',R.axis,lambda n:n<1)
        # When the first axis is missing, continue with the restored
        # rank-two operand to test the separate result error.
        rank = v['operand rank required 2'] or 2
        require('result rank required 1',R.shape,rank-1)
    elif site=='stack':
        test('operand 1 constructor',R.state,state_in_tensor)
        require('new axis length for two operands',R.shape,2)
    elif site=='child':
        require('parameters required 2',R.count,2)
        require('yields required 2',R.count,2)
        test('parameter 0 constructor',R.state,state_in_tensor)
        require('yield 0 rank required 1',R.shape,1)
        test('declared range after substitution',R.use_empty,empty)
        test('entry factors after substitution',R.product,too_large)
        test('N for constraint divisible by 2',R.shape,lambda n:n%2!=0)
    elif site=='child-entry':
        return list(child_entry(v))
    elif site=='writer-rows':
        require('submitted row 0 required result rank 1',R.shape,1)
        require('submitted row 1 sub operands',R.count,2)
    elif site=='writer-children':
        test('unused child 0 roll axis on vector',R.axis,lambda n:n>=1)
        test('unselected child 1 axis literal',R.shape,lambda n:n<0)
        require('parent operands required 2',R.count,2)
    else:
        raise ValueError(f'No comparison rules for {site}')
    assert checked==set(v), (site,checked^set(v))
    return failures
