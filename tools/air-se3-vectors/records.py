"""Typed graph fixtures. Order, reachability and the two views are computed here."""
import re
from functools import cache

from wire import AIR, SPEC, digest, encode, freeze, hexed, unhex
from verify import pack

SCHEMA = hexed(freeze(AIR))
REGISTERED = {name:'0x'+h for name, h in re.findall(
    r'^meaning (\S+) (\w+) bytes', (AIR/'examples-v1.txt').read_text(), re.M)}
ORDER = ['meaning', 'parameter', 'node', 'region']
KEY = ['key', 'threefry2x32', 1]
DTYPES = [x.split()[1] for x in SPEC['type']['dtype']['cases']]


def identity(typ, v):
    data = encode(typ, v)
    assert data == pack(typ, v)
    return hexed(digest(data, 'w1 air-se/3 ' + typ.replace('_', ' ')))


def port(t, role='value', name=None):
    return [t, [role] if isinstance(role, str) else role, name]


STRICT = port(['token', ['strict']])
LOG = port(['token', ['named', 'log']])


def length(k):
    return ['length', k]


def tensor(e, *dims, floor=None, unit=None):
    element = ['variable', e] if isinstance(e, int) else ['concrete', [e]]
    precision = [element, [floor] if floor else None, unit]
    if dims == ('*',):
        return ['shaped', precision]
    return ['tensor', precision, [[['literal', d] if isinstance(d, int) else d,
                                   ['none']] for d in dims]]


def number(t, i):
    width = 1 if t == 'bool' else int(t[1:]) // 8
    return ['number', [[t], hexed(i.to_bytes(width, 'little', signed=t[0]=='i'))]]


def primitive(p):
    variables = []
    names = []
    for line in p['elements']:
        name, types, unit = line.split(': ')
        names.append(name)
        variables.append([[[t] for t in types.split()], None if unit == 'none' else int(unit)])

    def rule(line):
        kind, value = line.split()
        if kind == 'group':
            return [kind, int(value)]
        if value == 'key':
            return ['one', port(KEY)]
        e, shape = value[:-1].split('[')
        dims = {'':[], '*':['*'], '2':[2], 'N':[length(0)]}[shape]
        return ['one', port(tensor(names.index(e) if e in names else e, *dims))]

    lengths = []
    if p['name'] == 'positions':
        lengths = [[['result', 0, [0]]]]
    settings, defaults = [], []
    for line in p['settings']:
        _, tag, presence = line.split(': ')
        if tag == 'length N':
            settings.append(['length', 0])
            lengths = [[['setting', 0]]]
        elif tag == 'literal':
            settings.append(['literal'])
        else:
            settings.append(['number', [tag.split()[1]], None, None])
        defaults.append([presence])
    kind, count = p['children'].split()
    sig = [variables, list(map(rule, p['operands'])), list(map(rule, p['results'])),
           settings, lengths, [], [kind, int(count)]]
    builtin = ['builtin', f"{p['dialect']}/{p['name']}@{p['version']}"]
    return [SCHEMA, p['dialect'], p['name'], p['version'], sig, defaults, builtin,
            [p['flow']], [[], p['total'], True, ['pure'], [p['control']]], [p['nan']],
            [p['numerics']], [list(map(int, x.split())) for x in p['commutes']],
            [p['text'], [[x] for x in p['faults']]], builtin, None, None, []]


@cache
def builtin(name):
    name, _, v = name.partition('@')
    p, = [p for p in SPEC['primitive'] if p['name']==name and p['version']==int(v or 1)]
    record = primitive(p)
    assert identity('meaning', record) == REGISTERED[record[6][1]], name
    return Operation(record)


class Operation:
    def __init__(self, value, body=None):
        self.value = value
        self.m = identity('meaning', value)
        self.body = body
        self.form = ['builtin', 'match', 'elementwise', 'table', 'worker'].index(value[6][0])


class Output:
    def __init__(self, record, index, producer=None):
        self.producer = producer
        self.index = index
        self.tag = 'node' if producer else 'parameter'
        self.value = record
        self.port = record[2][index] if producer else record[2]
        self.ref = [[self.tag], identity(self.tag, record), index if producer else 0]
        self.view = self.ref if not producer else [['node'], producer.view, index]


class Row:
    def __init__(self, operation, inputs, results, settings, children, instance, strict):
        self.op = operation
        self.children = children
        self.inputs = inputs
        self.strict = strict
        self.respects = operation.value[9] == ['respects'] and all(c.respects for c in children)
        self.value = [SCHEMA, operation.m, results, [settings, instance],
                      [c.root for c in children], [o.ref for o in inputs]]
        refs = [o.view if self.respects else o.ref for o in inputs]
        if self.respects:
            for i, j in operation.value[11]:
                if encode('reference', refs[i]) > encode('reference', refs[j]):
                    refs[i], refs[j] = refs[j], refs[i]
        ordered = not self.respects and operation.value[8][-1][0] in ('scan', 'while')
        self.view = identity('view_node', [SCHEMA, 'nan-canonical/1', 'nan-as-a-fact/1',
                             operation.m, results, [settings, instance],
                             [c.root if ordered else c.view for c in children], refs])
        self.outputs = [Output(self.value, j, self) for j in range(len(results))]


class Region:
    def __init__(self, params, lengths=0, strict=False, stop=False):
        self.params = [Output([SCHEMA, j, p], j) for j, p in enumerate(params)]
        self.token = Output([SCHEMA, len(params), STRICT], len(params)) if strict else None
        self.all_params = self.params + ([self.token] if strict else [])
        self.scope = [[['open', None] for _ in range(lengths)], []]
        self.stop = stop
        self.rows = []

    def row(self, op, inputs, results, settings=(), children=(), instance=None, strict=False):
        if isinstance(op, str):
            op = builtin(op)
        if strict:
            assert self.token
            inputs = inputs + [self.token]
            results = results + [STRICT]
        row = Row(op, inputs, results, list(settings), children, instance, strict)
        if strict:
            self.token = row.outputs[-1]
            return row.outputs[:-1]
        return row.outputs

    def finish(self, outputs, ports=None, states=(), starts=(), resets=(), entry=()):
        self.outputs = outputs + ([self.token] if self.token else [])
        if ports is None:
            ports = [port(o.port[0]) for o in outputs]
        self.exits = ports + ([STRICT] if self.token else [])
        seen = set()

        def visit(output):
            row = output.producer
            if row and row not in seen:
                seen.add(row)
                for item in row.inputs:
                    visit(item)
                self.rows.append(row)

        for o in self.outputs:
            visit(o)
        self.respects = all(r.respects for r in self.rows)
        self.value = [SCHEMA, [o.port for o in self.all_params], self.scope,
                      list(states), list(starts), list(resets),
                      [[['completion'] for _ in self.outputs], list(entry)],
                      [[p, o.ref] for p, o in zip(self.exits, self.outputs, strict=True)]]
        self.root = identity('region', self.value)
        self.view = identity('view_region', [SCHEMA, 'nan-canonical/1', 'nan-as-a-fact/1',
                             *self.value[1:-1], [[p, o.view] for p, o in zip(self.exits, self.outputs)]])
        return self


def entries(region):
    table = {}

    def add(tag, value):
        key = ORDER.index(tag), identity(tag, value)
        data = hexed(encode(tag, value))
        assert table.setdefault(key, data) == data

    def visit(g):
        add('region', g.value)
        for output in g.outputs:
            add(output.tag, output.value)
        for row in g.rows:
            add('meaning', row.op.value)
            for item in row.inputs:
                add(item.tag, item.value)
            for c in row.children:
                visit(c)
            if row.op.body:
                visit(row.op.body)

    visit(region)
    return [[[ORDER[i]], h, table[i, h]] for i, h in sorted(table)]


def exchange(region):
    return ['air-se/3', SCHEMA, region.root, entries(region)]


def definition(name, body, sig, rule, defaults=(), promise=None, commutes=()):
    dialect, name = name.split('/')
    flow = 'derived' if rule[0] == 'table' else 'tokenwise'
    return Operation([SCHEMA, dialect, name, 1, sig, list(defaults), rule, [flow],
                      [[], False, True, ['pure'], ['none']], ['respects'], ['elementwise'],
                      list(commutes), ['', []], ['region', body.root], promise,
                      None, [[['region'], body.root]]], body)


def signature(operands, results, domain=(), unit=None, settings=(), lengths=()):
    elements = [[[[t] for t in domain], unit]] if domain else []
    return [elements, [['one', p] for p in operands], [['one', p] for p in results],
            list(settings), list(lengths), [], ['exactly', 0]]


@cache
def same():
    p = port(tensor(0, length(0)))
    body = Region([p], 1)
    body.finish(body.params)
    return definition('mf.test/same', body,
                      signature([p], [p], DTYPES[:13], 0, lengths=[[['operand', 0, [0]]]]), ['match'])


@cache
def emit():
    code = ['builtin', 'mf.test/emit@1']
    sig = signature([LOG, port(tensor(0, '*'))], [LOG], ['f32', 'i32'])
    text = ('Write the array once to the log. A refusal before the write stops the program '
            'with WriteRefused, which exists only in this fixture.')
    return Operation([SCHEMA, 'mf.test', 'emit', 1, sig, [], code, ['opaque'],
                      [[['named', 'log']], False, True, ['none'], ['none']], ['observes'],
                      ['opaque'], [], [text, []], code, None, None, []])


def expression(line):
    """Read the expression notation in definitions-v1 without evaluating it."""
    tokens = iter(re.findall(r'-?\w+|[()\[\]]', line))
    token = next(tokens)

    def read():
        nonlocal token
        word = token
        token = next(tokens, None)
        if word.lstrip('-').isdigit():
            return int(word)
        out = [] if word == '[' else [word]
        if word == '[' or token == '(':
            if word != '[':
                token = next(tokens)
            while token not in (']', ')'):
                out.append(read())
            token = next(tokens, None)
        return out

    result = read()
    assert token is None
    return result


@cache
def roll():
    i64 = port(tensor('i64'))
    n, s = length(0), length(1)
    matrix = port(tensor(0, n, s))
    vector = port(tensor('i64', n))
    cube = port(tensor(0, n, s, length(2)))
    at = Region([i64, matrix, i64, i64], 2, True, True)
    i, x, d, size = at.params
    j, = at.row('sub', [i, d], [i64], strict=True)
    m, = at.row('mod', [j, size], [i64], strict=True)
    at.finish(at.row('index', [x, m], [port(tensor(0, s))], strict=True))
    block = Region([matrix, i64], 2, True, True)
    pos, = block.row('positions', [], [vector])
    size, = block.row('extent', [], [i64], [['length', n]])
    sliced = [number('u64', 1), number('u8', 0)]
    block.finish(block.row('map', [pos, *block.params, size], [matrix], sliced, [at], strict=True))
    body = Region([cube, i64], 3, True, True)
    body.finish(body.row('map', body.params, [cube], sliced, [block], strict=True))
    shaped = port(tensor(0, '*'))
    sig = signature([shaped], [shaped], DTYPES[:13], 0, [
        ['number', ['u8'], None, None], ['number', ['i32'], -8388608, 8388607]])
    lines = (AIR/'definitions-v1.txt').read_text().split('definition core.tensor/roll@1\n')[1]
    lines = lines.split('rule table\n')[1].split('flow derived')[0].splitlines()
    instructions = []
    for line in lines:
        op, args = line.split(' ', 1)
        if op == 'emit':
            instructions.append([op, None, expression(args.removeprefix('none '))])
        else:
            instructions.append([op, *[expression(x) for x in args.split(' else ')]])
    op = definition('core.tensor/roll', body, sig, ['table', [1, instructions]],
                    [['required'], ['required']], [True]*13)
    assert op.m == REGISTERED['core.tensor/roll@1'], op.m
    return op


def worked(first):
    x = tensor('f32', length(0))
    p = port(x)
    yes = Region([p, p], 1, True, True)
    yes.row(roll(), [yes.params[0]], [p], [number('u8', 0), number('i32', 1)], strict=True)
    yes.finish([yes.params[0]])
    no = Region([p, p], 1, True)
    no.finish([no.params[1]])
    g = Region([port(x, 'input'), port(tensor('bool'), 'input'), LOG], 1, True, True)
    x, selector, log = g.params
    a, = g.row(same(), [x], [p])
    b, = g.row(same(), [x], [p])
    if first:
        log, = g.row(emit(), [log, a], [LOG], strict=True)
    y, = g.row('cond', [selector, a, b], [p], children=[yes, no], strict=True)
    if not first:
        log, = g.row(emit(), [log, a], [LOG], strict=True)
    return g.finish([y, log])
