"""Map real little-endian test shards and join spans before forming any unit."""
import mmap
from pathlib import Path
import tempfile

import ids


def make(spec):
    width, limit = spec['width'], spec['shard_limit']
    records, pieces = [], []
    for ordinal, length in enumerate(spec['lengths']):
        record = b''.join((100*ordinal + j + 1).to_bytes(width, 'little') for j in range(length))
        records.append(record)
    source = b''.join(records)
    revision = ids.blob(source)
    start = 0
    for ordinal, data in enumerate(records):
        offset = 0
        while offset < len(data)//width:
            if not pieces or pieces[-1]['elements'] == limit:
                pieces.append(dict(elements=0, spans=[]))
            shard = pieces[-1]
            take = min(limit - shard['elements'], len(data)//width - offset)
            shard['spans'].append(dict(occurrence=[revision, 'train', ordinal], raw_start=start,
                                       raw_end=start+len(data), record_offset=offset,
                                       shard_offset=shard['elements'], length=take))
            shard['elements'] += take
            offset += take
        start += len(data)
    representation = 'U16' if width == 2 else 'U32'
    for i, shard in enumerate(pieces):
        data = source[i*limit*width:(i+1)*limit*width]
        shard.update(content=ids.blob(data), data=data.hex(), representation=representation)
    return dict(shard_plan=dict(max_elements=limit, representation=representation, parquet_profile=None),
                revision=revision, shards=pieces)


def read(manifest, lengths, require):
    with tempfile.TemporaryDirectory() as tmp:
        write_files(manifest, Path(tmp))
        return map_files(manifest, lengths, require, Path(tmp))


def write_files(manifest, directory):
    for i, shard in enumerate(manifest['shards']):
        (directory / str(i)).write_bytes(bytes.fromhex(shard['data']))


def map_files(manifest, lengths, require, directory):
    width = 2 if manifest['shard_plan']['representation'] == 'U16' else 4
    records = [bytearray() for _ in lengths]
    for i, shard in enumerate(manifest['shards']):
        path = directory / str(i)
        with path.open('rb') as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as data:
            require(len(data) == shard['elements']*width, 'span_length')
            require(ids.blob(data[:]) == shard['content'], 'shard_digest')
            pos = 0
            for span in shard['spans']:
                row = records[span['occurrence'][2]]
                require(span['shard_offset'] == pos and span['record_offset']*width == len(row),
                        'span_gap')
                end = pos + span['length']
                require(pos < end <= shard['elements'], 'span_length')
                row.extend(data[pos*width:end*width])
                pos = end
            require(pos == shard['elements'], 'span_length')
    require([len(row)//width for row in records] == lengths, 'span_length')
    require(ids.blob(b''.join(records)) == manifest['revision'], 'shard_digest')
    return records


def population(spec, records):
    w, width = spec['window'], spec['width']
    units, excluded = [], []
    for ordinal, row in enumerate(records):
        size = len(row)//width
        for start in range(0, size, w['stride'] if w else size):
            span = w['context'] + w['length'] + w['horizon'] if w else size
            count = min(size-start, span)
            targets = [start+w['context']+i+w['horizon'] for i in w['scored']] if w else []
            real = [t for t in targets if t < size]
            if count < span and (w['pad'] is None or not real):
                excluded.append([ordinal, start])
                continue
            payload = row[start*width:(start+count)*width]
            if count < span:
                payload += w['pad'].to_bytes(width, 'little') * (span-count)
            units.append(dict(record=ordinal, start=start, span=span, real=count,
                              valid=[j < count for j in range(span)], targets=real,
                              reset=True, data=payload.hex()))
    return units, excluded
