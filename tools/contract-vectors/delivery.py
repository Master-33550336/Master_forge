"""Admission examples. Both sides must pass the ordinary byte reader."""
from audit import read, require
from examples import encode, samples, scalar
from negatives import walk


def change(case, record, baseline, field, value, disposition):
    path = '.' + field
    kind, = [k for k, _, p, _ in walk(record, baseline) if p == path]
    before = encode(record, baseline)
    after = encode(record, baseline, replace=(path, encode(kind, value)))
    expected = dict((p, v) for _, v, p, _ in walk(record, baseline))
    for raw in (before, after):
        decoded = read(record, raw, set(), record)
        require(encode(record, decoded) == raw, case)
        for _, item, p, _ in walk(record, decoded):
            if p == path:
                require(item == (value if raw == after else expected[p]), case)
            elif not path.startswith(p + '.'):
                require(item == expected[p], case)
    require(before != after, case)
    return dict(case=case, record=record, baseline_hex=before.hex(), mutated_hex=after.hex(),
                field=record + path, disposition=disposition)


def admission(hashes):
    def ref(name):
        return scalar('digest', name)[0]

    def first(name):
        return samples(name, hashes, name)[0]

    authority = first('DeliveryAuthority')
    authority.update(attempt=2, epoch=1, fence=2, lease=2, reservation=2)
    effect = first('WorkerEffect')
    effect.update(attempt=2, sequence=1, fence=2, execution=authority['execution'])
    intent = effect['intent']
    intent.update(mapping=authority['occurrence_map'], program=authority['program'],
                  request=authority['request'], channel='write', position=1)
    comparison = dict(effect, role=['Comparison'], execution=ref('comparison'),
                      assignment=ref('comparison assignment'))
    for case, key, other in [
        ('change_binding', 'mapping', ref('other mapping')),
        ('change_payload', 'payload', '0x00ff81'),
        ('change_visit', 'visit', ref('other visit')),
        ('change_position', 'position', 2),
        ('change_strict_predecessor', 'strict_predecessor', ref('other predecessor')),
        ('change_id', 'occurrence', ref('other ID')),
    ]:
        yield change(case, 'WorkerEffect', comparison, 'intent.' + key, other,
                     'Difference')
    for key in ('dispatcher', 'recipient'):
        yield change('swap_' + key, 'DeliveryAuthority', authority, key, ref('other ' + key),
                     'Refuse conflicts')
    yield change('same_id_other_bytes', 'WorkerEffect', effect, 'intent.payload',
                 '0x00ff81', 'Refuse conflicts')

    recovery = first('DeliveryRecovery')
    recovery.update(prior_fence=1, predecessor=authority['predecessor'])
    yield change('worker_report_as_evidence', 'DeliveryRecovery', recovery, 'evidence',
                 ref('worker report'), 'Pending')
    yield change('comparison_dispatch', 'WorkerEffect', effect, 'role', ['Comparison'],
                 'Cannot dispatch')
    yield change('comparison_query', 'DeliveryAuthority', authority, 'dispatcher',
                 comparison['execution'], 'Cannot query')
    yield change('stale_fence', 'WorkerEffect', effect, 'fence', 1, 'Refuse conflicts')
    reply = first('WorkerContinuation')
    reply.update(attempt=2, sequence=1, fence=2)
    yield change('late_response', 'WorkerContinuation', reply, 'fence', 1,
                 'Reject late replies')
    evidence = first('RecipientEvidence')
    evidence.update(recipient=authority['recipient'], intent=intent, fence=2)
    evidence['result'][1]['contiguous_position'] = 1
    yield change('out_of_order_confirmation', 'RecipientEvidence', evidence,
                 'result.Confirmed.contiguous_position', 2, 'Hold gaps')
    yield change('skipped_settlement', 'DeliveryRecovery', recovery, 'settlement',
                 ref('no final settlement'), 'No retry before final settlement')
    yield change('reused_lease', 'DeliveryAuthority', authority, 'lease', 1,
                 'No query without a fresh lease')
    pending = dict(first('PendingDelivery'), intent=intent)
    yield change('retry_new_draw', 'PendingDelivery', pending, 'keys',
                 ref('keys after new draw'), 'No new draw')
