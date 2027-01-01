"""Read just the five weight definitions and their primitive-only bodies."""
import re
from functools import cache

from records import (AIR, DTYPES, Operation, Region, definition, expression,
                     length, number, port, tensor)
from wire import hexed

TEXT = (AIR/'definitions-v1.txt').read_text()
REGIONS = {s.split('(')[0]:s.strip().splitlines()
           for s in TEXT[TEXT.index('region copy('):].split('region ') if s}


class Scope:
    def __init__(self):
        self.elements = {}
        self.axes = {}

    def parse(self, text):
        name, dims = text[:-1].split('[')
        if name not in DTYPES:
            name = self.elements.setdefault(name, len(self.elements))
        axes = [int(k) if k.isdigit() else length(self.axes.setdefault(k, len(self.axes)))
                for k in dims.split(',') if k]
        return port(tensor(name,*axes))


def settings(op, values, scope):
    if not values:
        return []
    if op == 'const':
        kind, *bits = values.split()
        if kind == 'common':
            return [['common', bits[0:1]]]
        return [['literal',hexed(b''.join(int(v).to_bytes(8,'little') for v in bits))]]
    if op == 'extent':
        return [['length',length(scope.axes[values])]]
    types = {'map':['u64','u8'], 'scan':['u64','u64','u8','bool']}
    return [number(t, int(i) if i.isdigit() else int(i=='true'))
            for t,i in zip(types[op],values.split(', '),strict=True)]


def stopping(op, inputs, output, children):
    if op in ('quot','mod','index'):
        return True
    if op in ('add','mul','sub'):
        return inputs[0][0][1][0][0]=='variable' or inputs[0][0][1][0][1][0][0] in 'iu'
    if op == 'cast':
        return inputs[0] != output
    return any(c.stop for c in children)


@cache
def body(name, force=False):
    head, *lines = REGIONS[name]
    scope = Scope()
    params = {}
    for field in head.partition('(')[2].split(')')[0].split(', '):
        k, v = field.split(': ')
        params[k] = scope.parse(v)
    ports = dict(params)
    rows = []
    for line in lines:
        if not line:
            continue
        lhs, rhs = line.split(' = ')
        result, typ = lhs.split(': ')
        out = scope.parse(typ)
        match = re.fullmatch(r'(\w+)(?:\[([^]]+)\])?(?:\{([^}]+)\})?\((.*)\)',rhs)
        op, actual, names, args = match.groups()
        args = args.split(', ') if args else []
        children = [body(n) for n in names.split(', ')] if names else []
        stop = stopping(op,[ports[a] for a in args],out,children)
        if op=='cond' and stop:
            children = [body(n,True) for n in names.split(', ')]
        rows.append((result,op,args,out,settings(op,actual,scope),children,stop))
        ports[result] = out
    stop = any(r[-1] for r in rows)
    g = Region(list(params.values()), len(scope.axes), force or stop, stop)
    env = dict(zip(params,g.params))
    for result,op,args,out,actual,children,strict in rows:
        env[result], = g.row(op,[env[k] for k in args],[out],actual,children,strict=strict)
    return g.finish([env[head.split(' -> ')[1]]])


def weights():
    for block in TEXT.split('definition core.weights/')[1:]:
        head,*lines = block.split('\n\n')[0].splitlines()
        name = 'core.weights/' + head
        scope = Scope()
        domains, inputs, outputs, types, defaults, sources, instructions = [],[],[],[],[],[],[]
        for line in lines:
            key, arg = line.split(' ',1)
            if key=='element':
                _, domain, unit = arg.split(': ')
                assert unit=='none'
                domains.append([[[e] for e in domain.split()],None])
            elif key in ('operand','result'):
                ports = inputs if key=='operand' else outputs
                p = scope.parse(arg)
                for axis,(dim,_) in enumerate(p[0][2]):
                    if dim[1]==len(sources):
                        sources.append([[key,len(ports),[axis]]])
                ports.append(['one',p])
            elif key=='setting':
                _, declaration, presence = arg.split(': ')
                _, dtype, *bounds = declaration.split()
                types.append(['number',[dtype],*(list(map(int,bounds)) or [None,None])])
                defaults.append([presence])
            elif key=='body':
                g = body(arg)
            elif key=='numerics':
                numerics = arg
            elif key=='emit':
                instructions.append(['emit',None,expression(arg.removeprefix('none '))])
            elif key in ('let','need','gives'):
                instructions.append([key,*map(expression,arg.split(' else '))])
            else:
                assert (key,arg) in [('rule','table'),('flow','derived')]
        sig = [domains,inputs,outputs,types,sources,[],['exactly',0]]
        op = definition(name.split('@')[0],g,sig,['table',[len(inputs),instructions]],defaults)
        record = list(op.value)
        record[10] = [numerics]
        yield name,Operation(record,g)


@cache
def table_op(name):
    """Table operations used by the negative axis and element-count cases."""
    args = {'reduce_max':[['axes']], 'reshape':[], 'transpose':[['numbers',['u8']]]}[name]
    shape = port(tensor(0,'*'))
    domain = DTYPES[:4] if name=='reduce_max' else DTYPES[:13]
    from records import signature
    sig = signature([shape],[shape],domain,0,settings=args)
    text = TEXT.split('definition core.tensor/'+name+'@1\n')[1].split('\n\n')[0]
    instructions = []
    for line in text.split('rule table\n')[1].split('flow derived')[0].splitlines():
        op, arg = line.split(' ',1)
        if op=='emit':
            instructions.append(['emit',None,expression(arg.removeprefix('none '))])
        else:
            instructions.append([op,*map(expression,arg.split(' else '))])
    return definition('core.tensor/'+name,body(text.split('body ')[1]),sig,
                      ['table',[1,instructions]],[['required'] for _ in args],
                      [True]*4 if name=='reduce_max' else None)
