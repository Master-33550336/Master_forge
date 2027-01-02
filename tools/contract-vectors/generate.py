"""Regenerate in memory and check the corpus. Pass --write to save it."""
import argparse
import json
import sys
from pathlib import Path

# Isolated Python omits even the script's own directory.
if sys.flags.isolated:
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from adoption import adoptions
from audit import audit, check_refusals, fields, require
from delivery import admission
from examples import encode, identity, samples
from negatives import refusals
from policy import policies
from recipe import recipes
from shards import shards
from shard_plan import shard_plans
from schema import BASE, FIELDS, KINDS, PIN_REQUESTS, blob_id, digest, fingerprints, parquet_id


def generate(hashes):
    positive, negative = [], []
    for t, kind in KINDS.items():
        if kind != 'record':
            continue
        rows = []
        for i, obj in enumerate(samples(t, hashes, t)):
            raw = encode(t, obj)
            row = dict(id=f'{t}.{i}', record=t, value=obj, hex=raw.hex())
            if t == 'ComparisonRequest' or t in PIN_REQUESTS:
                row['object_id'] = blob_id(raw)
            if t == 'Arithmetic':
                row['schedule_id'] = identity(t, obj, hashes)
            if t == 'Program':
                row['program_id'] = identity(t, obj, hashes)
            rows.append(row)
        positive.extend(rows)
        negative.extend(refusals(t, rows))
    return positive, negative


def check_request_fields(record, requests):
    names = [name for name, _ in FIELDS[record]]
    require(len(requests) == 1 + len(names), f'{record} needs one change per field')
    baseline = fields(bytes.fromhex(requests[0]['hex']))
    for index, row in enumerate(requests[1:], 1):
        parts = fields(bytes.fromhex(row['hex']))
        changes = [i for i, (a, b) in enumerate(zip(baseline, parts, strict=True)) if a != b]
        require(changes == [index], f"expected only {names[index - 1]} to change")


def check_requests(rows):
    requests = [r for r in rows if r['record'] == 'ComparisonRequest']
    check_request_fields('ComparisonRequest', requests)
    pins = [r for r in rows if r['record'] in PIN_REQUESTS]
    for record in PIN_REQUESTS:
        check_request_fields(record, [r for r in pins if r['record'] == record])
    objects = requests + pins
    require(len({r['object_id'] for r in objects}) == len(objects), 'distinct request IDs')

    programs = {(r['value']['schedule_id'], '0x' + r['program_id'])
                for r in rows if r['record'] == 'Program'}
    for row in requests:
        for side in ('candidate', 'reference'):
            ref = row['value'][side]
            require((ref['schedule_id'], ref['program_id']) in programs, row['id'])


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


def check_digests(directory, hashes):
    expected = ''.join(f'{h.hex()}  {name}\n' for name, h in hashes.items())
    path = directory / 'digests.txt'
    if expected.encode() != path.read_bytes():
        raise SystemExit(f'Check {path}. Recomputed values follow.\n' + expected)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write', action='store_true')
    args = parser.parse_args()
    hashes = fingerprints()
    check_digests(BASE, hashes)
    for family in ('data', 'recipe', 'shards'):
        pin = digest('w1 contracts/1 schema', (BASE / family / 'README.md').read_bytes())
        require(f'# README digest = {pin.hex()}' in (BASE / f'{family}.toml').read_text().splitlines(),
                f'{family} README digest')
    policy = BASE / 'policy'
    definition = (policy / 'definition.toml').read_bytes()
    schema = digest('w1 contracts/1 schema', (BASE / 'README.md').read_bytes(), definition)
    check_digests(policy, {'definition.toml': schema})
    pin = digest('w1 contracts/1 schema', (BASE / 'adoption/README.md').read_bytes())
    require(f'# README digest = {pin.hex()}' in (BASE / 'adoption.toml').read_text().splitlines(),
            'adoption README digest')
    ids = policies(schema)
    positive, negative = generate(hashes)
    require(len({r['id'] for r in positive + negative}) == len(positive + negative), 'duplicate id')
    require(len({(r['record'], r['hex']) for r in positive + negative}) ==
            len(positive + negative), 'duplicate example')
    check_identities(positive, hashes)
    check_requests(positive)
    audit(positive, negative, encode)
    check_refusals(negative)
    adoption = list(adoptions(positive))
    require(len({r['case'] for r in adoption}) == len(adoption) == 29, 'adoption cases')
    delivery = list(admission(hashes))
    require(len(delivery) == len({r['case'] for r in delivery}) == 18, 'delivery cases')
    cases = list(recipes())
    require(len({r['case'] for r in cases}) == len(cases) == 72, 'recipe cases')
    require(sum(r['check'] == 'pair' for r in cases) == 26, 'recipe pairing matrix')
    profile, = [r for r in positive if r['record'] == 'ParquetProfile']
    require('0x' + blob_id(bytes.fromhex(profile['hex'])) == parquet_id(), 'Parquet profile ID')
    plans = list(shard_plans(negative))
    require(len({r['case'] for r in plans}) == len(plans) == 57, 'shard plan cases')
    shard_cases = list(shards())
    require(len({r['case'] for r in shard_cases}) == len(shard_cases) == 48, 'shard cases')
    directory = BASE / 'vectors'
    for name, rows in [('adoption-admission', adoption), ('positive', positive), ('negative', negative),
                       ('shard-plan-admission', plans),
                       ('shard-admission', shard_cases), ('recipe-admission', cases),
                       ('delivery-admission', delivery), ('policy-id', ids)]:
        path = directory / (name + '.jsonl')
        data = ''.join(json.dumps(r, separators=(',', ':'), allow_nan=False) + '\n' for r in rows)
        if args.write:
            directory.mkdir(exist_ok=True)
            path.write_bytes(data.encode())
        if not path.exists() or path.read_bytes() != data.encode():
            raise SystemExit(f'Check {path.name} against regenerated vectors.')
    print(f'{len(hashes)} family digests + 1 policy digest, {len({r["record"] for r in positive})} records, '
          f'{len(positive)} positive, {len(negative)} negative, {len(adoption)} adoption cases, '
          f'{len(plans)} shard plan cases, {len(shard_cases)} shard cases, {len(cases)} recipe cases, '
          f'{len(delivery)} delivery cases, {len(ids)} policy IDs')


if __name__ == '__main__':
    main()
