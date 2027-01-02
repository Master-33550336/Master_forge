"""Test phase 3 before phase 4 in the complete reader (section 13.1)."""
from direct import rows, case
from wire import frame, digest
from verify import split, table_check, tag, R


def combined():
    tested = 0
    for row in rows('refusals'):
        if row.get('type') != 'exchange' or row.get('phase') != 4:
            continue
        original = bytes.fromhex(row['hex'])
        assert table_check(original) is None
        profile, schema, root, table = split(original)
        entries = split(table)

        def compare(suffix, edited, answer):
            ordered = sorted(edited, key=lambda e: split(e)[:2])
            data = frame([profile, schema, root, frame(ordered)])
            assert table_check(data) == answer
            case(row['id'] + '-' + suffix, 'program', 'exchange', str(answer), data.hex())

        # Delete an M reached from a D. Keep every other entry unchanged.
        target = next(split(split(e)[2])[1] for e in entries if tag(split(e)[0]) == 2)
        rest = [e for e in entries if not (tag(split(e)[0]) == 0 and split(e)[1] == target)]
        assert len(rest) == len(entries) - 1
        compare('missing', rest, R.missing_digest)

        # Damage only the ID of the final entry and restore table ordering.
        kind, key, body = split(entries[-1])
        bad = frame([kind, bytes([key[0] ^ 1]) + key[1:], body])
        compare('bad-digest', entries[:-1] + [bad], R.entry_digest)

        # Add an unused parameter with a valid ID and an existing port.
        port = next(split(split(e)[2])[2] for e in entries if tag(split(e)[0]) == 1)
        raw = frame([schema, (99).to_bytes(8, 'little'), port])
        key = digest(raw, 'w1 air-se/3 parameter')
        extra = frame([bytes([1]) + bytes(11), key, raw])
        compare('surplus', entries + [extra], R.surplus)
        tested += 1
    assert tested


if __name__ == '__main__':
    combined()
