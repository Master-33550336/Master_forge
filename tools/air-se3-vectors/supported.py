"""Admitted staged fixtures. Reject any field outside these closed shapes."""
import json
from schema_data import SPEC
from verify import R,pack
from audit_stages import graph, writer
from audit_storage import PROFILE


def exact(value,*choices):
    # Python equality alone would identify False with 0 and 1.0 with 1.
    encoded = json.dumps(value,sort_keys=True,allow_nan=False)
    if not any(encoded==json.dumps(c,sort_keys=True) for c in choices):
        raise ValueError('Unsupported fixture shape or field value')


def locations(row):
    stage = row['stage']
    if stage=='child-entry':
        v = row['input']
        assert set(v)=={'bindings','constraint'}
        exact(v['constraint'],['within',['length',0],[['literal',3],['length',1]]])
        exact(v['bindings'],[None,2],[1,4],[1,2])
        x,n = v['bindings']
        if 3>n:
            yield 'range after substitution',R.use_empty
        if x is not None and not 3<=x<=n:
            yield 'membership after substitution',R.shape
    elif stage=='writer':
        v = row['input']
        exact(v['child0_axis'],['literal',3],['add',['literal',1],['literal',2]])
        x,y = ['length',0],['length',1]
        equality = ['equal',x,y]
        exact(v['equal'],[equality],[equality,['equal',y,x]])
        exact(v['child1_rank'],1,SPEC['limit']['axes']+1)
        exact(v['sub_operands'],1,2)
        yield from writer(v)
    elif stage in ('after digest validation','after ID validation'):
        stored = stage=='after ID validation'
        if stored:
            exact(row['root'],'A')
            exact(row['nodes'],['A','B'],['A','B','C'])
            edges = [['A','B'],['A','C']]
            exact(row['edges'],edges,edges+[['B','A']])
            names = {R.object_cycle:'recursive-object',R.missing_object:'later-missing'}
        else:
            exact(row['root'],'R')
            exact(row['nodes'],['M','D','R'],['M','D','R','P'],['M','D','R','P','Q'])
            edges = [['R','D'],['D','M'],['D','P']]
            exact(row['edges'],edges,edges+[['M','R']])
            names = {R.missing_digest:'dangling',R.cycle:'cycle',R.surplus:'surplus'}
        for rule in graph(row['nodes'],row['edges'],row['root'],stored):
            yield names[rule],rule
    elif stage=='definition result count':
        submitted = row['submitted']
        assert set(submitted)=={'result','emit'}
        repeat,port,count = submitted['result']
        exact(repeat,'repeat')
        exact(port,[['tensor',[['concrete',['f32']],None,None],[]],['value'],None])
        for expr in (count,submitted['emit']):
            assert len(expr)==2 and expr[0]=='int' and type(expr[1]) is int
            pack('expr',expr)
        limit = SPEC['limit']['results']
        exact([count[1],submitted['emit'][1]],[0,0],[limit+1,limit+1],[2,1])
        if not 1<=count[1]<=SPEC['limit']['results'] or count!=submitted['emit']:
            yield 'repeat count',R.signature_count
    elif stage=='record auxiliary':
        data = bytes.fromhex(row['hex'])
        assert data[:-2]==b'\x0dmf-air-aux/03'+bytes.fromhex(PROFILE) and data[-1:]==b'\x00'
        assert data[-2] in (4,5,7,8,9)
        yield 'kind',R.kind
    else:
        raise ValueError(f'No complete validator for {stage}')
