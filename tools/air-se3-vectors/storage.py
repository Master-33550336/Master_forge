"""Stored objects for complete, independently replayable region closures."""
from collections import Counter
from functools import cache

from records import DTYPES, REGISTERED, SCHEMA, Region, definition, port, tensor, length, signature
from wire import digest, encode, hexed, n, u64, unhex


def t(b):
    return n(len(b)) + b


def many(items):
    seq = list(items)
    return n(len(seq)) + b''.join(seq)


def cuts(deciders, lists=False):
    low, high, mask = (8, 64, 15) if lists else (16, 256, 63)
    start, ends = 0, []
    while start < len(deciders):
        backup = None
        for end in range(start + low, min(len(deciders), start + high) + 1):
            if not deciders[end-1] & mask:
                break
            if not deciders[end-1] & (mask >> 2):
                backup = end
        else:
            end = len(deciders) if len(deciders) <= start + high else backup or start + high
        ends.append(end)
        start = end
    return ends


def window(items):
    h = [digest(item) for item in items]
    return [digest(b''.join(h[max(0, j-7):j+1]))[0] for j in range(len(h))]


def groups(items, ends):
    start = 0
    for end in ends:
        yield items[start:end]
        start = end


def unique(values):
    return list(dict.fromkeys(values))


def oid(kind, data):
    tag = b'mf-object/1 ' + kind.encode()
    return digest(u64(len(tag)) + tag + u64(len(data)) + data)


class Store:
    def __init__(self, changes=()):
        self.changes = set(changes)
        self.objects = {}
        self.profile = self.put('blob', encode('storage_profile', ['air-core/3','air-se/3',SCHEMA]))
        self.components = {}
        self.ends = {}

    def put(self, kind, data):
        key = oid(kind, data)
        self.objects[key.hex()] = [kind, data.hex()]
        return key

    def aux(self, code, payload):
        return self.put('blob', t(b'mf-air-aux/03') + self.profile + n(code) + t(payload))

    def component(self, op, changes):
        errors = changes & {'meaning','dependency','meaning-surplus'} if op.body else set()
        key = op.m,frozenset(errors)
        if key not in self.components:
            dependencies = []
            if op.body:
                target = self.aux(0, n(1) + self.region(op.body, False))
                dependencies.append(n(1) + target)
            if 'dependency' in errors:
                dependencies.clear()
            data = t(encode('meaning', op.value)) + n(op.form ^ int('meaning' in errors)) + many(dependencies)
            if 'meaning-surplus' in errors:
                data += n(0)
            self.components[key] = self.aux(0, n(0) + self.put('air-meaning', data))
        return self.components[key]

    def tree(self, kind, items, ends, page, changes):
        if not items:
            return n(0)
        level = [(self.put(kind, page(group)), len(group)) for group in groups(items, ends)]
        height = 0
        while len(level) > 1:
            ends = cuts([key[0] for key, _ in level], True)
            parents = []
            for group in groups(level, ends):
                data = many(key + n(size) for key, size in group)
                parents.append((self.put('air-list', data), sum(size for _, size in group)))
            level = parents
            height += 1
        key, size = level[0]
        fault = {'air-parameters':'tree','air-rows':'row-tree','air-gaps':'gap-tree'}[kind]
        return n(height) + key + n(size + int(fault in changes))

    def region(self, graph, top=True, bad_summary=False):
        changes = self.changes if top else set()
        params = graph.value[1]

        def parameter_page(group):
            types = unique(encode('type', p[0]) for p in group)
            if 'dictionary' in changes:
                types.append(types[0])
            data = many(map(t, types)) + many(
                n(types.index(encode('type', typ))) + t(encode('role', role))
                + t(encode('option(text(text))', name)) for typ, role, name in group)

            return data + (n(0) if 'page-surplus' in changes else b'')

        page_ends = {}
        ends = cuts(window([t(encode('port', p)) for p in params]))
        if 'parameter-cut' in changes:
            ends = [1, len(params)]
        page_ends['air-parameters'] = ends
        parameters = self.tree('air-parameters', params, ends, parameter_page, changes)
        rows = list(graph.rows)
        if 'order' in changes:
            rows[:2] = rows[1::-1]
        positions = {r:i for i, r in enumerate(rows)}
        counts = Counter(o.producer for r in rows for o in (r.inputs[:-1] if r.strict else r.inputs))
        shared = [i for i, r in enumerate(rows) if counts[r] >= 8]
        if 'shared' in changes:
            shared = []
        gaps = [n(j-i) for i, j in zip([-1]+shared, shared)]
        page_ends['air-gaps'] = cuts([digest(g)[0] for g in gaps])
        gap_tree = self.tree('air-gaps', gaps, page_ends['air-gaps'], b''.join, changes)

        def link(o, here, exiting=False):
            if not o.producer:
                kind, value = 0, o.index
            else:
                pos = positions[o.producer]
                kind, value = (2, shared.index(pos)) if not exiting and pos in shared else (1, here-pos)
            p = o.port
            index = 0 if not o.producer else o.index
            if exiting:
                if 'kind-link' in changes:
                    kind = 3
                if 'port-link' in changes:
                    p = port(tensor('i32'))
                if 'dangling-link' in changes:
                    value = 999
            explicit = bool(index) or (exiting and 'zero-link' in changes)
            return n(8*value+2*kind+int(explicit)) + (n(index) if explicit else b'') + t(encode('port', p))

        exits = graph.outputs[:-1] if graph.token and 'strict' not in changes else graph.outputs
        exits_id = self.aux(3, many(link(o, len(rows), True) for o in exits))
        parts, canonical = [], []
        for i, r in enumerate(rows):
            component = self.component(r.op, changes)
            results = [t(encode('port', p)) for p in r.value[2]]
            attrs = t(encode('attributes', r.value[3]))
            instance = r.value[3][1]
            if 'instance' in changes and i == 0:
                instance = 0
            opt = n(0) if instance is None else n(1) + n(instance)
            children = self.aux(1, many(self.aux(0, n(1)+self.region(
                c, False, j==0 and 'child-summary' in changes)) for j,c in enumerate(r.children)))
            args = r.inputs[:-1] if r.strict else r.inputs
            inputs = self.aux(2, many(link(o, i) for o in args))
            parts.append((component, r.strict, results, attrs, opt, children, inputs))
            canonical.append(component + n(r.strict) + many(results) + attrs + opt + children + inputs)

        def row_page(group):
            ops = unique(r[0] for r in group)
            ports = unique(p for r in group for p in r[2])
            children = unique(r[5] for r in group)
            inputs = unique(r[6] for r in group)
            if 'row-dictionary' in changes:
                ops.append(ops[0])
            data = many(ops) + many(ports) + many(children) + many(inputs) + many(
                n(2*ops.index(op)+bit) + many(n(ports.index(p)) for p in ps) + attrs + opt
                + n(children.index(c)) + n(inputs.index(i)) for op, bit, ps, attrs, opt, c, i in group)

            return data + (n(0) if 'row-surplus' in changes else b'')

        ends = cuts(window(canonical))
        if 'cut' in changes:
            ends = [1, len(rows)]
        page_ends['air-rows'] = ends
        row_tree = self.tree('air-rows', parts, ends, row_page, changes)
        channels = many(t(encode('channel', p[0][1])) for p in graph.exits if p[0][0]=='token')
        stop = 2 if 'flag' in changes else int(graph.stop) ^ int(bad_summary or 'summary' in changes)
        payload = channels + n(stop) + n(0)
        envelope = b'mf-air-aux/04' if 'aux-header' in changes else b'mf-air-aux/03'
        summary = self.put('blob',t(envelope)+self.profile+n(4 if 'kind' in changes else 6)
                           +t(payload)+(n(0) if 'aux-surplus' in changes else b''))
        boundary = encode('region_boundary', [*graph.value[2:7], graph.exits])
        data = (b'MF-AIR\x05' + self.profile + t(boundary) + n(len(params)) + parameters
                + exits_id + n(len(rows)) + row_tree + n(len(gaps)) + gap_tree + summary)
        if 'header' in changes:
            data = b'MF-AIR\x04' + data[7:]
        if 'profile-id' in changes:
            data = data[:7] + bytes(32) + data[39:]
        if 'short' in changes:
            data = data[:-1]
        if 'surplus' in changes:
            data += n(0)
        if 'limit' in changes or 'number' in changes:
            at = 39 + len(t(boundary))
            data = data[:at] + (n(65537) if 'limit' in changes else b'\x80\x00') + data[at+1:]
        if top:
            self.ends = page_ends
        return self.put('air-region', data)

    def manifest(self, key, root, parents=(), generation=0, source=None, bad=None, names=b'x'):
        lock = self.put('blob', b'fixture registry')
        provenance = self.put('blob', b'fixture provenance')
        attachments = [(0, self.put('blob', names)), (1, provenance)]
        if bad == 'provenance':
            attachments.pop()
        if bad == 'order':
            attachments.reverse()
        if bad == 'double':
            attachments.insert(0,attachments[0])
        src = n(0) if source is None else n(1) + self.put('blob', source)
        data = (b'MF-REV\x01' + many(parents) + n(generation) + key + unhex(root)
                + self.profile + lock + src + many(n(i) + h for i, h in attachments))
        return self.put('manifest', data)


@cache
def add():
    scalar = port(tensor(0))
    lane = Region([scalar, scalar], strict=True, stop=True)
    lane.finish(lane.row('add', lane.params, [scalar], strict=True))
    vector = port(tensor(0, length(0)))
    body = Region([vector, vector], 1, True, True)
    from records import number
    body.finish(body.row('map', body.params, [vector], [number('u64',2),number('u8',0)],
                         [lane], strict=True))
    shaped = port(tensor(0, '*'))
    op = definition('core.tensor/add', body, signature([shaped, shaped], [shaped], DTYPES[:12], 0),
                    ['elementwise'], commutes=[[0,1]])
    assert op.m == REGISTERED['core.tensor/add@1']
    return op


def chain(size, fan):
    p = port(tensor('f32', 4))
    g = Region([port(p[0], 'input')])
    x, = g.params
    first, = g.row(add(), [x,x], [p])
    last = first
    for j in range(1, size):
        arg = first if j % 3 == 0 and j <= 3*fan else x
        last, = g.row(add(), [last,arg], [p])
    return g.finish([last])
