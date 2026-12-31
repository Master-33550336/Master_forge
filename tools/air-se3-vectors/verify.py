"""Separate implementation: write lengths back into a single buffer."""
import re
import struct
from schema_data import AIR, TYPES, digest
from rules import registry

# Keep a separate copy, so a change to the writer cannot change a replay.
R = registry()


def schema_digest():
    data = bytearray(struct.pack('<Q',2))
    for name in ('v1.toml','README.md'):
        contents = (AIR/name).read_bytes()
        data.extend(struct.pack('<Q',len(contents)))
        data.extend(contents)
    return digest(bytes(data),'w1 air-se/3 schema')


def pack(typ, value):
    buf = bytearray()

    def group(types, args):
        buf.extend(struct.pack('<Q', len(args)))
        for key, arg in zip(types, args, strict=True):
            pos = len(buf)
            buf.extend(bytes(8))
            emit(key, arg)
            struct.pack_into('<Q', buf, pos, len(buf) - pos - 8)

    def emit(key, arg):
        if key in TYPES:
            spec = TYPES[key]
            if 'fields' in spec:
                group([line.partition(': ')[-1] for line in spec['fields']], arg)
            else:
                case, *items = arg
                line, = [s for s in spec['cases'] if s.split()[1].rstrip(':') == case]
                buf.extend(struct.pack('<I', int(line.split()[0])))
                descriptors = re.split(r'\b\w+: ', line.partition(': ')[2])[1:]
                group([x.removesuffix(', ') for x in descriptors], items)
        elif key.startswith('option'):
            buf.extend(struct.pack('<I', int(arg is not None)))
            if arg is None:
                group([], [])
            else:
                group([key[7:-1]], [arg])
        elif key.startswith(('list(', 'set(')):
            item = key[5:key.rfind(',')] if key[0] == 'l' else key[4:key.rfind(',')]
            if key[0] == 's' and len(arg)>1:
                arg = sorted(arg, key=lambda x: pack(item, x))
            group([item] * len(arg), arg)
        elif key.startswith('text'):
            buf.extend(bytes(arg, 'utf-8'))
        elif key == 'digest' or key.startswith('bytes'):
            buf.extend(bytes.fromhex(arg.removeprefix('0x')))
        else:
            fmt = {'bool':'?', 'u8':'B', 'u32':'I', 'u64':'Q', 'i64':'q'}[key]
            buf.extend(struct.pack('<' + fmt, arg))

    emit(typ, value)
    return bytes(buf)


def varint(i):
    groups = [i >> shift & 127 for shift in range(0, max(1, i.bit_length()), 7)]
    return bytes([v + 128 for v in groups[:-1]] + groups[-1:])


def split_object(kind, data):
    """Read field boundaries independently of the store builder."""
    pos = 0
    parts = []

    def skip(size):
        nonlocal pos
        pos += size
        assert pos <= len(data)

    def integer():
        at = pos
        while data[pos] & 128:
            skip(1)
        skip(1)
        i = sum((byte&127) << (7*j) for j,byte in enumerate(data[at:pos]))
        assert varint(i) == data[at:pos]
        return i

    def block():
        skip(integer())

    def end():
        parts.append(pos)

    def option():
        if integer():
            skip(32)

    if kind == 'air-region':
        skip(7)
        end()
        skip(32)
        end()
        block()
        end()
        for i in range(3):
            count = integer()
            end()
            height = integer()
            if count:
                skip(32)
                assert height <= 8 and integer()==count
            else:
                assert not height
            end()
            if i==0:
                skip(32)
                end()
        skip(32)
        end()
    elif kind=='air-parameters':
        for _ in range(integer()):
            block()
        end()
        for _ in range(integer()):
            integer()
            block()
            block()
        end()
    elif kind=='air-list':
        integer()
        end()
        while pos<len(data):
            skip(32)
            integer()
            end()
    elif kind=='air-rows':
        skip(32*integer())
        end()
        for _ in range(integer()):
            block()
        end()
        for _ in range(2):
            skip(32*integer())
            end()
        count = integer()
        end()
        for _ in range(count):
            integer()
            for _ in range(integer()):
                integer()
            block()
            if integer():
                integer()
            integer()
            integer()
        end()
    elif kind=='air-meaning':
        block()
        end()
        integer()
        end()
        for _ in range(integer()):
            integer()
            skip(32)
        end()
    elif kind=='air-gaps':
        while pos<len(data):
            integer()
            end()
    elif kind=='manifest':
        skip(7)
        end()
        skip(32*integer())
        end()
        integer()
        end()
        for _ in range(4):
            skip(32)
            end()
        option()
        end()
        for _ in range(integer()):
            integer()
            skip(32)
        end()
    elif kind=='blob' and data.startswith(b'\rmf-air-aux/03'):
        block()
        end()
        skip(32)
        end()
        integer()
        end()
        block()
        end()
    else:
        # Plain blobs include the profile, source, lock and attachment values.
        return [data]
    assert pos==len(data)
    return [data[a:b] for a,b in zip([0]+parts,parts)]


def stored_fields(files, objects):
    by_kind = {}
    for key,(kind,encoded) in objects.items():
        data = bytes.fromhex(encoded)
        tag = ('mf-object/1 '+kind).encode()
        assert digest(struct.pack('<Q',len(tag))+tag+struct.pack('<Q',len(data))+data).hex()==key
        parts = split_object(kind,data)
        if kind=='blob' and len(parts)==1:
            continue
        if kind not in by_kind or len(data)<len(by_kind[kind][0]):
            by_kind[kind] = data,parts
    # A single gap has no neighbour to swap. Exercise the stream separately.
    by_kind['air-gaps'] = b'\x01\x80\x01',[varint(1),varint(128)]
    for kind,(data,parts) in sorted(by_kind.items()):
        mutations = {'missing':data[:-len(parts[-1])], 'extra':data+b'\0',
                     'repeated':data+parts[-1], 'swapped':parts[1]+parts[0]+b''.join(parts[2:])}
        files['stored-fields'].append(dict(kind=kind,hex=data.hex(),parts=[p.hex() for p in parts],
            mutations={k:v.hex() for k,v in mutations.items()},answer='object ID must differ'))


def split(b):
    count, = struct.unpack_from('<Q', b)
    pos = 8
    values = []
    for _ in range(count):
        size, = struct.unpack_from('<Q', b, pos)
        pos += 8
        values.append(b[pos:pos+size])
        pos += size
    assert pos == len(b), f"Fields need {pos} bytes, tuple has {len(b)}"
    return values

def tag(b):
    return struct.unpack_from('<I',b)[0]


def table_check(data):
    """Check the envelope, digest edges and reachability of our exchange fixtures."""

    def reference(b):
        kind,h,_ = split(b)
        return tag(kind),h

    profile,schema,root,table = split(data)
    if profile != b'air-se/3':
        return R.profile
    if schema != schema_digest():
        return R.schema
    entries = [split(entry) for entry in split(table)]
    keys = [(tag(k),h) for k,h,_ in entries]
    if len(set(keys))!=len(keys):
        return R.duplicate
    if keys!=sorted(keys):
        return R.order
    edges = {}
    for k,h,b in entries:
        kind = tag(k)
        context = 'w1 air-se/3 '+['meaning','parameter','node','region'][kind]
        if digest(b,context)!=h:
            return R.entry_digest
        record = split(b)
        links = []
        if kind==0:
            if tag(record[13])==2:
                links.append((3,split(record[13][4:])[0]))
            for dep in split(record[-1]):
                dep_kind,target = split(dep)
                if tag(dep_kind)<2:
                    links.append(([0,3][tag(dep_kind)],target))
        elif kind==2:
            links.append((0,record[1]))
            links.extend((3,h) for h in split(record[4]))
            links.extend(map(reference,split(record[5])))
        elif kind==3:
            links.extend(reference(split(y)[1]) for y in split(record[7]))
        edges[kind,h] = links
    if (3,root) not in edges or any(e not in edges for refs in edges.values() for e in refs):
        return R.missing_digest
    reached = set()
    stack = [(3,root)]
    while stack:
        key = stack.pop()
        if key not in reached:
            reached.add(key)
            stack.extend(edges[key])
    if len(reached)!=len(edges):
        return R.surplus
    return None
