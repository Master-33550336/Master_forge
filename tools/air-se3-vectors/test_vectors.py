"""Acceptance checks from the two version 1 schemas."""
import unittest

from wire import AIR, STORE, encode, n, digest, freeze, sample, variants
from verify import pack


class Bytes(unittest.TestCase):
    def test_freeze(self):
        self.assertEqual(freeze(AIR).hex(), 'fb81e777c908b4068bce2adf0733fd199111b323743b0e6659b263def38e8228')
        self.assertEqual(freeze(STORE).hex(), 'e7e9615cc339f0fb2b9b5b5cc27498fddd6e4e30234b5f1b1e11ca221760989b')
        self.assertEqual(digest(b'').hex(), 'af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262')

    def test_options(self):
        self.assertEqual(encode('option(u64)', None), bytes(12))
        self.assertEqual(encode('option(u64)', 0), bytes.fromhex('01000000010000000000000008000000000000000000000000000000'))
        self.assertEqual(encode('i64', -2**63), bytes(7) + b'\x80')
        self.assertEqual(n(300), bytes.fromhex('ac02'))
        self.assertEqual(n(2**64-1), b'\xff'*9 + b'\1')

    def test_constructors(self):
        for typ, case in variants():
            value = sample(typ, case)
            self.assertEqual(encode(typ, value), pack(typ, value), (typ, case))


class Records(unittest.TestCase):
    def test_primitives(self):
        from records import primitive, REGISTERED, identity, SPEC
        for p in SPEC['primitive']:
            v = primitive(p)
            tag = f'{v[1]}/{v[2]}@{v[3]}'
            self.assertEqual(identity('meaning', v), REGISTERED[tag], tag)

    def test_worked(self):
        from records import worked, exchange
        for first, ordered, view, plain in [
            (True, 'c2c3254530acaf760199510e67109210be2b90bb50b6c15736c0eba45e9518e4',
             '1822c0bfe92410e57ad645f261439c2cc5e5f3394534b69ad4637db7f4bf754b',
             'af2062c121e3bf8ef95e73553ccacdff098dde403dfa6edfa2634801604498de'),
            (False, 'd5db6c919bcbf58dca1d80e1e71c2cc9921bacddf5e2032e54f9a4fb91c31e74',
             '044be9171ececb08de503e4ffb2e51265ea74769d0d4189daa533a5d4ae85dc2',
             '9f9f5e1e528e364a2af01afacfa3a092ec78f6669bade081b42ab343caf23202')]:
            region = worked(first)
            self.assertEqual(region.root, '0x' + ordered)
            self.assertEqual(region.view, '0x' + view)
            x = exchange(region)
            self.assertEqual(len(x[3]), 44)
            self.assertEqual(digest(encode('exchange', x)).hex(), plain)


class Storage(unittest.TestCase):
    def test_record(self):
        from storage import Store, chain
        from records import worked
        for graph, expected in [
            (worked(True), '331ad498ebd38ee1c9386b5d92d9361731b75f49fe323e436ff793a55cd4e5ef'),
            (worked(False), 'd6048577e087be40d4dc7ac762010a8ab109311f55b625b90743108355c0f646'),
            (chain(300, 7), '6a6b003896f5577490a7fdbe0c34a92c0d61b1f940719a66182bfbe544f89ee2')]:
            self.assertEqual(Store().region(graph).hex(), expected)

    def test_cuts(self):
        from storage import cuts
        self.assertEqual(cuts([1]*15 + [16, 0, 16] + [1]*239), [17, 257])
        self.assertEqual(cuts([1]*15 + [16] + [1]*238 + [16, 1, 1]), [255, 257])
        self.assertEqual(cuts([0]*35), [16, 32, 35])


class Corpus(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from generate import build
        cls.files,cls.manifest = build()

    def test_coverage(self):
        from wire import SPEC, STORAGE
        files, manifest = self.files, self.manifest
        for schema, source in [('air',SPEC),('storage',STORAGE)]:
            refused = {(v['name'],v['reason'],v.get('phase')) for v in source['refusal']}
            got = {(v['name'],v['reason'],v.get('phase')) for v in files['refusals']
                   if v['schema']==schema and 'also' not in v}
            self.assertTrue(refused <= got, refused - got)
        self.assertGreaterEqual(manifest['generated']['count'], 10000)
        self.assertEqual(len(files['generated']), 100)

    def test_weights(self):
        from weights import weights
        from records import REGISTERED
        for name, op in weights():
            self.assertEqual(op.m, REGISTERED[name], name)

    def test_manifest_negative_controls(self):
        import json
        import tempfile
        from pathlib import Path
        from hashlib import sha256
        from check import check
        with tempfile.TemporaryDirectory() as root:
            dest = Path(root)
            data = b'{"value":1}\n'
            path = dest/'one.jsonl'
            path.write_bytes(data)
            item = dict(count=1,sha256=sha256(data).hexdigest())
            manifest = dest/'manifest.json'
            manifest.write_text(json.dumps({'files':{path.name:item}}))
            check(dest)
            for changed in (b'',b'{"value":2}\n',data+data):
                path.write_bytes(changed)
                with self.assertRaises(ValueError):
                    check(dest)
            path.unlink()
            with self.assertRaises(ValueError):
                check(dest)

    def test_table_meanings(self):
        from weights import table_op
        from records import REGISTERED
        for name in ('reshape','transpose','reduce_max'):
            self.assertEqual(table_op(name).m, REGISTERED[f'core.tensor/{name}@1'])

    def test_storage_fields(self):
        from wire import STORAGE
        files = self.files
        got = {case['kind'] for case in files['stored-fields']}
        self.assertEqual(got,set(STORAGE['object']['types']))
        for case in files['stored-fields']:
            parts = case['parts']
            self.assertEqual(''.join(parts),case['hex'])
            for changed in case['mutations'].values():
                self.assertNotEqual(case['hex'],changed)

    def test_pairs_and_reachability(self):
        from records import exchange
        from generate import graphs
        files = self.files
        cases = {v['id'] for v in files['pairs']}
        self.assertTrue({'signed-zero','NaN-payload','source-selector','threshold-equality',
                         'fault-order','second-child','fresh-range','role-floor','untied-slot',
                         'formal-input-index','mandatory-failing-occurrence','state-reset'} <= cases)
        self.assertEqual(len({v['digest'] for v in files['roles']}),9)
        self.assertEqual(len({v['family'] for v in files['scenarios'] if v['family'].startswith('G2-')}),12)
        g = dict(graphs())['sdk-weight-unread-parameter']
        keys = {entry[1] for entry in exchange(g)[3]}
        self.assertNotIn(g.params[2].ref[1],keys)
        self.assertIn(g.params[1].ref[1],keys)

    def test_refusal_stages(self):
        from verify import table_check
        for item in self.files['graphs']+self.files['bodies']:
            if 'exchange' in item:
                self.assertEqual(table_check(bytes.fromhex(item['exchange'])),None,item['id'])
        for item in self.files['refusals']:
            if item.get('type')=='exchange':
                expected = item['name']+'/'+item['reason'] if item['phase']<=3 else None
                self.assertEqual(table_check(bytes.fromhex(item['hex'])),expected,item['id'])

    def test_fixture_ids(self):
        for name,records in self.files.items():
            ids = [row['id'] for row in records if 'id' in row]
            self.assertEqual(len(set(ids)),len(ids),name)
        self.assertEqual({row['refused_use'] for row in self.files['refusals'] if 'refused_use' in row},
                         {'map_without_slices','condition_unit'})
