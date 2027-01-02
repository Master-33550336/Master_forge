"""Publish and cold-read both private records, then check the reference trace."""
from argparse import ArgumentParser
import os
from pathlib import Path
import struct
import subprocess
import tempfile

from direct import rows
from inputs import raw
from ordered_proof import fixture, prove
from records import exchange, worked
from storage import Store, n, oid, t
from verify import table_check
from wire import digest, encode


def projection(g, store):
    # Each path names a row occurrence, even when two rows have one D.
    result = {}
    operations = {}

    def region(graph):
        key = store.region(graph, False).hex()
        if key in result:
            return key
        indexes = {r: i for i, r in enumerate(graph.rows)}

        def links(values):
            return ','.join(f'r{indexes[o.producer]}.{o.index}' if o.producer else f'p{o.index}'
                            for o in values)

        lines = [('region', key, graph.root[2:], len(graph.all_params), int(graph.stop), 0, links(graph.outputs))]
        for i, row in enumerate(graph.rows):
            if row.op.body:
                region(row.op.body)
            start = t(encode('meaning', row.op.value)).hex()
            h, = [oid for oid, (kind, data) in store.objects.items()
                  if kind == 'air-meaning' and data.startswith(start)]
            operations[h] = row.op.value[2]
            children = ','.join(region(c) for c in row.children)
            lines.append(('row', i, h, len(row.outputs), links(row.inputs), children))
        result[key] = [' '.join(map(str, line)) for line in lines]
        return key

    region(g)
    return result, operations


def cold(binary, store, manifest):
    objects = ''.join(f'{kind} {key} {data}\n' for key, (kind, data) in store.objects.items())
    with tempfile.TemporaryDirectory(prefix='mf-side-') as root:
        for action, body in [('worked-write', objects), ('worked-read', '')]:
            run = subprocess.run([binary, '--exact', 'store::tests::crash::side_table_fixture'],
                                 env=dict(os.environ, MF_SIDE_FIXTURE=action), cwd=root,
                                 text=True, input=body, stdout=subprocess.PIPE, check=False)
            assert run.returncode == 0 and '1 passed' in run.stdout, run.stdout
        lines = (Path(root) / 'checked').read_text().splitlines()
    assert lines.pop(0) == 'manifest ' + manifest
    return lines


def event(request, record, visit):
    data = t(request) + bytes.fromhex(record) + n(1) + n(visit)
    key = oid('test-event', data)
    tag = b'mf-object/1 test-event'
    frame = lambda b: struct.pack('<Q', len(b)) + b
    assert key == digest(frame(tag) + frame(data))
    return key


def reference(binary, order, record):
    first = order[2] == 'emit'
    cond, emit = (3, 2) if first else (2, 3)
    run = subprocess.run([binary], input=' '.join(order), text=True, stdout=subprocess.PIPE, check=True)
    expected = []
    for yes in (0, 1):
        for size in (0, 1, 3):
            bits = b''.join(struct.pack('<f', x) for x in (-0., 1.5, -2.)[:size])
            fault = yes and not size
            wrote = first or not fault
            visits = []
            for i in range(4):
                visits.append(str(i))
                if i == cond and yes:
                    visits.append(f'{i}.0.0')
                    if fault:
                        break
            result = 'EmptyAxis' if fault else 'value:' + bits.hex()
            payload = bytes([1, 1, size]) + bits
            entry = f'{emit}:' + payload.hex() if wrote else '-'
            strict = int(wrote) + int(yes and not fault)
            expected.append(f'{size} {yes} {result} {int(wrote)} {strict} {entry} ' + ','.join(visits))
            if wrote:
                request = bytes([size, yes])
                key = event(request, record, emit)
                assert key != event(request, record, cond)
                assert key != event(request + b'x', record, emit)
    assert run.stdout.splitlines() == expected, (run.stdout, expected)
    print(record, *expected, sep='\n')


def main(platform, worker, proof, lean):
    pool = {r['id']: [r['kind'], r['hex']] for r in rows('objects')}
    checked = {}
    for r in rows('graphs'):
        if r['id'] not in ('emit-first', 'emit-last'):
            continue
        assert r['id'] not in checked
        g = worked(r['id'] == 'emit-first')
        assert g.root == r['root'] and raw('exchange', exchange(g)) == r['exchange']
        assert table_check(bytes.fromhex(r['exchange'])) is None
        store = Store()
        head = store.region(g)
        assert head.hex() == r['stored']
        assert store.objects == {k: pool[k] for k in r['objects']}
        manifest = store.manifest(head, g.root)
        expected, names = projection(g, store)
        actual = cold(platform, store, manifest.hex())
        assert actual == [line for key in sorted(expected) for line in expected[key]]
        start = actual.index(expected[r['stored']][0]) + 1
        order = [names[line.split()[2]] for line in actual[start:start + 4]]
        print(r['id'], g.root, *order, len(expected), 'regions')
        reference(worker, order, head.hex())
        checked[r['id']] = fixture(actual, names, r['stored']), r
    assert checked.keys() == {'emit-first', 'emit-last'}
    if proof:
        prove(checked, proof, lean)


if __name__ == '__main__':
    if not __debug__:
        raise SystemExit('Run Python with assertions enabled')
    parser = ArgumentParser(description=__doc__)
    parser.add_argument('platform', type=Path)
    parser.add_argument('worker', type=Path)
    parser.add_argument('--proof', type=Path, help='create or verify this Lean source, then prove it')
    parser.add_argument('--lean', default='lean')
    args = parser.parse_args()
    main(args.platform.resolve(), args.worker.resolve(), args.proof, args.lean)
