"""Map real little-endian test shards and join spans before forming any unit."""
import mmap
from pathlib import Path
import tempfile

import ids


def read(spec, require):
    with tempfile.TemporaryDirectory() as tmp:
        write_files(spec, Path(tmp))
        return map_files(spec, require, Path(tmp))


def write_files(spec, directory):
    for doc in spec['manifests']:
        for shard in doc['shards']:
            key = shard['content'][2:]
            (directory / key).write_bytes(bytes.fromhex(spec['blobs'][key]))


def map_files(spec, require, directory):
    records = []
    for doc in spec['manifests']:
        width = 2 if doc['shard_plan']['representation'] == ['U16'] else 4
        rows = [bytearray() for _ in range(doc['validation']['accepted'])]
        limit = doc['shard_plan']['max_elements']
        for index, shard in enumerate(doc['shards']):
            require(shard['elements'] <= limit, 'span_length')
            if index + 1 < len(doc['shards']):
                require(shard['elements'] == limit, 'span_length')
            key = shard['content'][2:]
            with (directory / key).open('rb') as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as data:
                require(len(data) == shard['elements']*width, 'span_length')
                require(ids.blob(data[:]) == key, 'shard_digest')
                pos = 0
                for span in shard['spans']:
                    row = rows[span['occurrence']['ordinal']]
                    require(span['shard_offset'] == pos and span['record_offset']*width == len(row),
                            'span_gap')
                    end = pos + span['length']
                    require(pos < end <= shard['elements'], 'span_length')
                    row.extend(data[pos*width:end*width])
                    pos = end
                require(pos == shard['elements'], 'span_length')
        require(ids.blob(b''.join(rows)) == doc['sources'][0]['content'][2:], 'shard_digest')
        records.extend(rows)
    require([len(row)//spec['width'] for row in records] == spec['lengths'], 'span_length')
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
