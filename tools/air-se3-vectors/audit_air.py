"""Independent reconstruction of the complete exchange and State fixtures.

Only the ports and definition forms exercised by the doubles are accepted.
Rebuild every preimage with the second writer, including references. Reject
any other bytes rather than silently treating them as valid context.
"""
import re
from copy import deepcopy
from math import prod

from schema_data import AIR, SPEC, digest
from verify import R, pack, schema_digest, split, table_check, tag

SCHEMA = '0x'+schema_digest().hex()
CALL = '0x'+re.search(r'^meaning core.ctrl/call@1 (\w+) bytes',
                      (AIR/'examples-v1.txt').read_text(),re.M)[1]


def identity(kind,value):
    return '0x'+digest(pack(kind,value),'w1 air-se/3 '+kind).hex()


def vector(dims,formal=False):
    element = ['variable',0] if formal else ['concrete',['f32']]
    axes = [[['length',i] if formal else ['literal',n],['none']] for i,n in enumerate(dims)]
    return [['tensor',[element,None,None],axes],['value'],None]


def passthrough(p,scope):
    ref = [['parameter'],identity('parameter',[SCHEMA,0,p]),0]
    return [SCHEMA,[p],scope,[],[],[],[[['completion']],[]],[[p,ref]]]


def state_region(data):
    fields = split(data)
    assert len(fields)==8
    parameter, = split(fields[1])
    if tag(split(parameter)[0]) not in {int(x.split()[0]) for x in SPEC['type']['type']['cases']}:
        yield R.tag
        return
    port = [['state',['tensor',[['concrete',['f32']],['f32'],None],[]]],
            ['state',['recurrent'],2],None]
    ref = [['parameter'],identity('parameter',[SCHEMA,0,port]),0]
    repeated = fields[5]==pack('list(reset, states)',[['zeros']])
    region = [SCHEMA,[port],[[],[]],[[0,0]],[['zeros']],[['zeros' if repeated else 'start']],
              [[['completion']],[]],[[port,ref]]]
    expected = split(pack('region',region))
    # A fault in the parameter is earlier than any error in the yield.
    assert fields[:-1]==expected[:-1], 'Unexpected field before State yields'
    if fields[-1]==(2).to_bytes(8,'little'):
        yield R.short
    else:
        assert fields[-1]==expected[-1]
    if repeated:
        yield R.spelling


def signature_port(raw,formal,rank):
    # Read the entire port of the supported one(port) signature. The
    # enclosing meaning is packed again below, checking every other byte.
    entry, = split(raw)
    encoded, = split(entry[4:])
    t,role,name = split(encoded)
    result = deepcopy(formal)
    errors = []
    if tag(t)==5:
        result[0] = ['term','expr']
        errors.append(('type',R.signature_operation))
    if role!=pack('role',['value']):
        result[1] = ['input']
    if name!=pack('option(text(text))',None):
        result[2] = 'y'
    if result[1]!=['value']:
        errors.append(('role',R.signature_role))
    if result[2] is not None:
        errors.append(('name',R.signature_role))
    if tag(t)==0:
        precision,axes = split(t[4:])
        _,floor,unit = split(precision)
        if unit!=pack('option(text(text))',None):
            assert role==pack('role',['value']) and name==pack('option(text(text))',None)
            assert axes==pack('list(axis, axes)',formal[0][2]) and not tag(floor)
            result[0][1][2] = 's'
            errors.append(('unit',R.signature_unit))
        first = split(split(axes)[0])[0]
        if tag(first)==0:
            i = int.from_bytes(split(first[4:])[0],'little')
            assert i==0 or (rank==1 and i==1)
            result[0][2][0][0] = ['length',i]
            if i>=rank:
                errors.append(('length',R.signature_dangling))
        if tag(floor):
            result[0][1][1] = ['f32']
            errors.append(('floor',R.signature_floor))
        if tag(first)==4:
            result[0][2][0][0] = ['quotient',['length',0],0]
            errors.append(('divisor',R.signature_shape))
    return result,errors


def definition(data,body,formal,rank):
    m = split(data)
    sig = split(m[4])
    rule = {0:['builtin','mf.test/copy_fixture@1'],1:['match'],3:['table',[1,[]]]}[tag(m[6])]
    domain = [[s.split()[1]] for s in SPEC['type']['dtype']['cases'][:13]] if rank==1 else [['f32']]
    if not split(split(split(sig[0])[0])[0]):
        domain = []
    defaults = [['required']] if split(m[5]) else []
    sources = []
    for i,slot in enumerate(split(sig[4])):
        sources.append([['operand',0,[i]],['result',0,[i]]][:len(split(slot))])
    constraints = [['within',['length',0],[['literal',3],['literal',2]]]] if split(sig[5]) else []
    deps = [[['region'],body]] if split(m[16]) else []
    claim = [True] if tag(m[14]) else None
    name = 'copy_fixture' if rank==1 else 'two_lengths'
    operand,operand_errors = signature_port(sig[1],formal,rank)
    result,result_errors = signature_port(sig[2],formal,rank)
    assert all(place=='unit' for place,_ in operand_errors)
    assert all(place!='unit' for place,_ in result_errors)
    if rank==2:
        assert not operand_errors and not result_errors
    signature = [[[domain,0 if rank==1 else None]],[['one',operand]],[['one',result]],[],
                 sources,constraints,['exactly',0]]
    expected = [SCHEMA,'mf.test',name,1,signature,defaults,rule,['tokenwise'],
                [[],False,True,['pure'],['none']],['respects'],['elementwise'],[],
                ['',[]],['region',body],claim,None,deps]
    assert pack('meaning',expected)==data and len(sources)==rank
    # §13.1 phase 4. Scan all slots at each step.
    if rule[0]=='builtin':
        yield 'form',R.form
    if not domain:
        yield 'binders',R.binders
    if defaults:
        yield 'defaults',R.defaults
    for side,errors in [('operand',operand_errors),('result',result_errors)]:
        for place,error in errors:
            yield f'{side} 0 {place}',error
    for i,slot in enumerate(sources):
        if not slot:
            yield f'length {i}',R.signature_unbound
    for i,slot in enumerate(sources):
        if len(slot)>1:
            yield f'length {i}',R.signature_multiple
    if constraints:
        yield 'signature_empty',R.signature_empty
    if rule[0]=='table' and not rule[1][1]:
        yield 'rule',R.rule
    if not deps:
        yield 'dependencies',R.dependencies
    if claim and len(claim)!=len(domain):
        yield 'claim',R.claim


def exchange(data):
    for _,rule in exchange_trace(data):
        yield rule


def exchange_trace(data):
    early = table_check(data)
    if early:
        raise ValueError(f'Unexpected envelope or table error: {early}')
    _,_,root,table = split(data)
    entries = {}
    tags = SPEC['hash']['primal_tags']
    for k,h,b in map(split,split(table)):
        kind = tags[tag(k)]
        assert k==pack('record_tag',[kind])
        entries[kind,'0x'+h.hex()] = b
    assert len(entries)==len(split(table))

    def require(kind,record):
        key = identity(kind,record)
        assert entries.pop((kind,key))==pack(kind,record)
        return key

    (meaning,m), = [(h,b) for (k,h),b in entries.items() if k=='meaning']
    del entries['meaning',meaning]
    (node,raw), = [(h,b) for (k,h),b in entries.items() if k=='node']
    if meaning==CALL:
        actual = vector([1])
        _,child = next((h,b) for (k,h),b in entries.items() if k=='region' and h!='0x'+root.hex())
        constraints = [['divisible',['literal',1],2]] if split(split(split(child)[2])[1]) else []
        child_id = require('region',passthrough(actual,[[],constraints]))
        children = [child_id]
        has_input = bool(split(split(raw)[5]))
        if constraints:
            yield 'shape',R.shape
        if not has_input:
            yield 'count',R.count
    else:
        rank = {'copy_fixture':1,'two_lengths':2}[split(m)[2].decode()]
        dims = [3,4][:rank]
        actual,formal = vector(dims),vector(dims,True)
        body = require('region',passthrough(formal,[[['open',None]]*rank,[]]))
        require('parameter',[SCHEMA,0,formal])
        yield from definition(m,body,formal,rank)
        children = []
        has_input = True
    param = require('parameter',[SCHEMA,0,actual])
    refs = [[['parameter'],param,0]] if has_input else []
    require('node',[SCHEMA,meaning,[actual],[[],None],children,refs])
    main = [SCHEMA,[actual] if has_input else [],[[],[]],[],[],[],
            [[['completion']],[]],[[actual,[['node'],node,0]]]]
    assert require('region',main)=='0x'+root.hex()
    assert not entries
