"""Full repeated list items where the exchange budget permits them."""
from direct import case, rows
from inputs import raw
from wire import SPEC, u64


def checks():
    for r in rows('limits'):
        if r['schema'] == 'air':
            case(f"{r['limit']}-{r['value']}", 'local', 'limit',
                 str(int(r['within_limit'])), r['limit'], r['hex'])
    for r in rows('counts'):
        n = r['count']
        if 'item' in r:
            item = bytes.fromhex(r['item'])
            size = 8 + n * (8 + len(item))
            if size > SPEC['limit']['exchange_bytes']:
                # Prefix and isolated count are already checked in inputs.
                # Do not allocate an exchange larger than the format.
                assert r['type'] == 'list(entry, exchange_rows)'
                continue
            case(r['id'], 'local', 'repeated-list', 'accept', r['type'], r['prefix'], r['item'])
        elif 'entries' in r:
            assert r['entries'] == 'divisible(length(0), i+1) in unsigned byte order for 0 <= i < count'
            # All the entries have the same shape and size. Vary only the
            # divisor. Test the reference layout at both endpoints.
            template = bytes.fromhex(raw('constraint', ['divisible', ['length', 0], 1]))
            assert template[-8:] == u64(1)
            if n:
                assert template[:-8] + u64(n) == bytes.fromhex(raw('constraint', ['divisible', ['length', 0], n]))
            case(r['id'], 'local', 'sorted-set', 'accept', r['type'], r['prefix'], template.hex())


if __name__ == '__main__':
    checks()
