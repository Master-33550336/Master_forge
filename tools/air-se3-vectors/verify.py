"""Separate implementation: write lengths back into a single buffer."""
import re
import struct
from wire import TYPES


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
            if key[0] == 's':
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
