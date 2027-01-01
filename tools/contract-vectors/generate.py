"""Regenerate in memory and check the corpus. Pass --write to save it."""
import argparse
import json

from audit import audit, check_refusals, fields, require
from examples import encode, identity, samples
from negatives import refusals
from schema import BASE, KINDS, digest, fingerprints


def generate(hashes):
    positive, negative = [], []
    for t, kind in KINDS.items():
        if kind != 'record':
            continue
        rows = []
        for i, obj in enumerate(samples(t, hashes, t)):
            row = dict(id=f'{t}.{i}', record=t, value=obj, hex=encode(t, obj).hex())
            if t == 'Arithmetic':
                row['schedule_id'] = identity(t, obj, hashes)
            if t == 'Program':
                row['program_id'] = identity(t, obj, hashes)
            rows.append(row)
        positive.extend(rows)
        negative.extend(refusals(t, rows))
    return positive, negative


def check_identities(rows, hashes):
    schedules = {r['hex']: r['schedule_id'] for r in rows if r['record'] == 'Arithmetic'}
    programs = set()
    for row in rows:
        if row['record'] != 'Program':
            continue
        raw = bytes.fromhex(row['hex'])
        _, schedule, arithmetic, _, _ = fields(raw)
        require(schedule.hex() == schedules.get(arithmetic.hex()), row['id'])
        require(schedule == digest('w1 arithmetic/1', hashes['arithmetic.toml'], arithmetic), row['id'])
        program = digest('w1 program/1', hashes['program.toml'], raw).hex()
        require(program == row['program_id'] and program not in programs, row['id'])
        programs.add(program)
    require(len(programs) == len(schedules) + 2, 'check placement and map variants')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write', action='store_true')
    args = parser.parse_args()
    hashes = fingerprints()
    expected = ''.join(f'{h.hex()}  {name}\n' for name, h in hashes.items())
    published = (BASE / 'digests.txt').read_text()
    if expected != published:
        raise SystemExit('Check schema digests. Recomputed values follow.\n' + expected)
    positive, negative = generate(hashes)
    require(len({r['id'] for r in positive + negative}) == len(positive + negative), 'duplicate id')
    require(len({(r['record'], r['hex']) for r in positive + negative}) ==
            len(positive + negative), 'duplicate example')
    check_identities(positive, hashes)
    audit(positive, negative, encode)
    check_refusals(negative)
    directory = BASE / 'vectors'
    for name, rows in [('positive', positive), ('negative', negative)]:
        path = directory / (name + '.jsonl')
        data = ''.join(json.dumps(r, separators=(',', ':'), allow_nan=False) + '\n' for r in rows)
        if args.write:
            directory.mkdir(exist_ok=True)
            path.write_bytes(data.encode())
        if not path.exists() or path.read_bytes() != data.encode():
            raise SystemExit(f'Check {path.name} against regenerated vectors.')
    print(f'{len(hashes)} digests, {len({r["record"] for r in positive})} records, '
          f'{len(positive)} positive, {len(negative)} negative')


if __name__ == '__main__':
    main()
