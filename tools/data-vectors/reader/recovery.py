"""Abrupt exit tests for the vector reader. Only test processes exit early."""
from collections import deque
import json
import os
from pathlib import Path
import tempfile

import ids
import reader as r
import shards


def exercise(spec, out, stats):
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        journal = directory / 'committed'
        shards.write_files(spec['manifest'], directory)
        events = ['delivery'] * len(out['positions'])
        events += ['cut' for c in out['cursors'] if 'cut' in c]
        events += ['install'] * (len(spec['chain'])-1)
        for stop in range(len(events)):
            journal.unlink(missing_ok=True)
            pid = os.fork()
            if pid == 0:
                try:
                    run_until(spec, out, directory, journal, stop)
                except BaseException:
                    import traceback
                    traceback.print_exc()
                os._exit(1)
            _, code = os.waitpid(pid, 0)
            assert os.waitstatus_to_exitcode(code) == 86, (spec['case'], stop)
            state = json.loads(journal.read_text())
            stored = state['stored']
            expected = spec['cursor'] if not stored['k'] else out['cursors'][stored['k']-1]
            assert stored == expected
            units, tables, blocks = open_files(spec, directory)
            r.admit(spec, tables, blocks, stored, expected)
            live = r.restore(stored, state['cut']) if stored['k'] else stored
            # An interrupted install is completed from the supplied decision.
            # Replaying an installed decision must not append it again.
            refs = state['installed']
            for seg in spec['chain'][1:]:
                if seg['boundary'] == live['k']:
                    refs = r.install(refs, seg, state['cut'])
            assert refs == [s['id'] for s in spec['chain'] if s['boundary'] <= live['k']]
            r.permutation.cache_clear()
            suffix = list(r.deliver(spec, tables, units, blocks, live, live['world']))
            assert suffix == out['positions'][live['i']:]
            stats['process_exits'] += 1


def open_files(spec, directory):
    records = shards.map_files(spec['manifest'], spec['lengths'], r.require, directory)
    units, _ = shards.population(spec, records)
    tables, blocks = r.resolve(spec, spec['program'], units)
    return units, tables, blocks


def run_until(spec, out, directory, journal, stop):
    def checkpoint():
        nonlocal stop
        if stop == 0:
            os._exit(86)
        stop -= 1

    units, tables, blocks = open_files(spec, directory)
    zero = spec['cursor']
    state = dict(stored=zero, cut=None, installed=zero['chain'])
    journal.write_text(json.dumps(state))
    stream = iter(r.deliver(spec, tables, units, blocks, zero, zero['world']))
    delivered = issued = 0
    queue = deque()
    for cursor in out['cursors']:
        # Keep up to two batches in memory, stopping at a pending change.
        for future in out['cursors'][cursor['k']-1:cursor['k']+1]:
            if future['chain'] != state['installed'] or future['i'] <= issued:
                continue
            batch = [next(stream) for _ in range(issued, future['i'])]
            queue.append((ids.fixture(batch), batch))
            issued = future['i']
        reference, batch = queue.popleft()
        planned = out['positions'][delivered:cursor['i']]
        r.verify_batch(planned, batch, ids.fixture(planned), reference)
        for item in batch:
            assert item == out['positions'][delivered]
            delivered += 1
            checkpoint()
        assert delivered == cursor['i']
        if 'cut' in cursor:
            assert cursor['chain'] == state['installed']
            state.update(stored=cursor, cut=cursor['cut'])
            journal.write_text(json.dumps(state))
            checkpoint()
            for seg in spec['chain'][1:]:
                if seg['boundary'] == cursor['k']:
                    state['installed'] = r.install(state['installed'], seg, cursor['cut'])
                    journal.write_text(json.dumps(state))
                    checkpoint()
