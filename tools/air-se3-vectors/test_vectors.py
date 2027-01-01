"""Acceptance checks from the two version 1 schemas."""
import unittest

from wire import AIR, STORE, encode, n, digest, freeze, sample, variants
from verify import pack


class Bytes(unittest.TestCase):
    def test_freeze(self):
        self.assertEqual(freeze(AIR).hex(), '01c8312cb632dc6fa9135dec5f03086ef6bf3ad4c1c3b0fbc22e89e05377276f')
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
            (True, '304fabe369741e76dcde78294c0002e692102364fb2f975958b2304a0e29389e',
             'fb9f2dd06ac40037046f6692a3e2b6d916e518d9173ce650397934c662f6785e',
             '839d21a0d51842cd3132bbeae291d89c92911a695dd5c043bcbbbcef790e0f34'),
            (False, '7dedb855fbaa2786824b62701418858013dd28885b4c4566bc962a4c9e663a57',
             '02fa052538a29320ee15e64db258d858f3baeba569e162a3965fb520cb39c593',
             'dff57c0f402832b959b1db9c9b14129e7d11d4eeff5b20315c0b3b1daaa9cc40')]:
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
            (worked(True), 'a9ffcf100971503d82bc8b81f813c215129dca184be1512b80a09d1ef48eb3bb'),
            (worked(False), '8d24ddb65942aa5a2f4963fbcb7c3e388b140ef43e5f134f9c47770f5341d601'),
            (chain(300, 7), '580b63e2bfe949da6b1e05c7396628dabc9980594b6cd14a5ff0eb22ca55d9d6')]:
            self.assertEqual(Store().region(graph).hex(), expected)

    def test_cuts(self):
        from storage import cuts
        self.assertEqual(cuts([1]*15 + [16, 0, 16] + [1]*239), [17, 257])
        self.assertEqual(cuts([1]*15 + [16] + [1]*238 + [16, 1, 1]), [255, 257])
        self.assertEqual(cuts([0]*35), [16, 32, 35])


def diagnose(row,pool,reference):
    """Keep partial regression checks on proposals outside the evidence path."""
    from audit_doubles import Result, validate
    from audit_stages import staged
    from audit_storage import InvalidNumber, stored_checks
    from verify import R
    if 'objects' in row:
        try:
            hits = stored_checks(row,pool,reference)
        except InvalidNumber:
            hits = [('number',R.number)]
    elif 'input' in row:
        hits = staged(row['stage'],row['input'])
    else:
        return validate(row)
    errors = [(place,r.schema,r.phase,r.name,r.reason) for place,r in hits]
    return Result(errors[0] if errors else None,errors)


class Corpus(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from generate import build
        cls.files,cls.manifest = build()
        cls.all_cases = cls.files['refusals']+[r['case'] for r in cls.files['J-pending']]

    def test_coverage(self):
        from wire import SPEC, STORAGE
        files, manifest = self.files, self.manifest
        for schema, source in [('air',SPEC),('storage',STORAGE)]:
            refused = {(v['name'],v['reason'],v.get('phase')) for v in source['refusal']}
            got = {(v['name'],v['reason'],v.get('phase')) for v in self.all_cases
                   if v['schema']==schema and 'also' not in v}
            # The generated-value limits have no field on the wire (§13.4).
            guards = {(check['name'],check['reason'],check['phase'])
                      for r in files['limits'] if r['schema']==schema
                      for check in r.get('refusals',[])}
            if schema=='air':
                proof = {(r['expected'].name,r['expected'].reason,r['phases']['expected'])
                         for r in files['scenarios'] if r['family']=='proof'
                         and 'phases' in r and 'expected' in r['phases']}
                # The existing refusal corpus still covers every old wire condition.
                self.assertEqual(len(proof-got-guards),22)
                self.assertEqual(proof & guards,{('LimitExceeded','definition proof',4),
                                                ('LimitExceeded','count or length',4),
                                                ('LimitExceeded','count or length',5)})
                self.assertEqual(refused-got-guards,proof-got-guards)
                got |= proof
            self.assertEqual(refused,got|guards)
            kept = {(v['name'],v['reason'],v.get('phase')) for v in files['refusals']
                    if v['schema']==schema and 'also' not in v}
            if schema=='air':
                # Phase 6 rights need directly constructed definitions.
                self.assertEqual(len(kept),61)
                for test in files['definition-tests']:
                    if test['source']=='refusals':
                        kept.add((*test['expected'].split('/'),test['phase']))
            self.assertEqual(len(kept),63 if schema=='air' else 13)
        self.assertGreaterEqual(manifest['generated']['count'], 10000)
        self.assertEqual(len(files['generated']), 100)

    def test_rule_limits(self):
        # §13.4, including the one-byte excess even though slots cost eight.
        limits = {(r['limit'],r['value']):r for r in self.files['limits'] if r['schema']=='air'}
        for name,cap in [('rule_items',256),('rule_operations',4194304),
                         ('rule_visits',2097152),('rule_live_bytes',1048576),('proof_steps',1048576)]:
            for value in (cap-1,cap,cap+1):
                row = limits[name,value]
                self.assertEqual(bytes.fromhex(row['hex']),pack('u64',value))
                self.assertEqual(row['within_limit'],value<=cap)
                if value<=cap:
                    self.assertNotIn('refusals',row)
                    continue
                sites = [('encoded',2),('definition',4),('row step 5',5),('row step 11',5)]
                if name=='proof_steps':
                    self.assertEqual(row['refusals'],[dict(site='definition',phase=4,
                        name='LimitExceeded',reason='definition proof')])
                    continue
                if name!='rule_items':
                    sites = [('row step 11',5)]
                self.assertEqual(row['refusals'],[dict(site=site,phase=phase,
                    name='LimitExceeded',reason='count or length') for site,phase in sites])

    def test_proof_scenarios(self):
        rows = {r['id']:r for r in self.files['scenarios'] if r['family']=='proof'}
        for key,answer in [('setting','RuleSettingOverflow/setting'),
                           ('item','RuleItemOverflow/setting item'),
                           ('range','NegativeRangeEnd/range end'),
                           ('at-low','RuleIndexOutside/at index'),
                           ('at-high','RuleIndexOutside/at index'),
                           ('stride','StrideIndexOutside/stride index'),
                           ('find','RuleValueNotFound/find'),
                           ('add','RuleAddOverflow/add'),
                           ('sub','RuleSubtractOverflow/sub'),
                           ('mod-negative','RuleDivisorInvalid/mod divisor'),
                           ('exponent','NegativeExponent/power exponent'),
                           ('power','RulePowerOverflow/power result'),
                           ('extent','NegativeDigitExtent/digit extent'),
                           ('step','NegativeDigitStep/digit step'),
                           ('gives','NegativeGivenAxis/gives axis'),
                           ('reduction','NegativeReductionLength/reduction length'),
                           ('bits-negative-field','NegativeBitField/bits field'),
                           ('bits-negative-start','NegativeBitStart/bits start'),
                           ('bits-negative-count','NegativeBitCount/bits count'),
                           ('bits-start','BitStartOutside/bits start'),
                           ('bits-count','BitCountOutside/bits count'),
                           ('bits-child-mod','RuleDivisorInvalid/mod divisor'),
                           ('bits-child-add','RuleAddOverflow/add'),
                           ('hn','DefinitionInvalid/rule'),
                           ('ba','PortMismatch/count'),
                           ('ab','LimitExceeded/count or length'),
                           ('limited','LimitExceeded/definition proof'),
                           ('domain-empty','EmptyRuleDomain/no assignment'),
                           ('open-both','PortMismatch/open count')]:
            self.assertEqual(rows[key]['expected'],answer,key)
            self.assertEqual(rows[key]['phases']['expected'],5 if key=='open-both' else 4)
        self.assertEqual(rows['hn']['witness'],[2,1])
        self.assertEqual(rows['ba']['witness'],[1,0])
        self.assertEqual(rows['ab']['witness'],[0,1])
        self.assertEqual(rows['limited']['limit'],1048576)
        for key,at in [('bits-child-mod',1),('bits-child-add',2)]:
            control = rows[key+'-ok']
            self.assertEqual(control['expr'],['bits',['int',63],['int',at],['int',1]])
            self.assertEqual(control['value'],1)
        for name in ('bits','digits','group_dequantize','codebook','codebook_scaled'):
            for suffix in ('','-ok'):
                row = rows['weight-'+name+suffix]
                self.assertEqual(row['expected'],'accept' if suffix else 'ProductTooLarge/i64')
                self.assertEqual(row['step'],11)
                cols = row['declared'][1]
                if name=='bits':
                    values = [8*row['operands'][0][1],cols*row['settings'][0]]
                    self.assertEqual(values[0],values[1])
                else:
                    width = row['operands'][int(name!='digits')][1]
                    values = [(width-1)*8,width*8]
                    self.assertLess(values[0],cols)
                    self.assertLessEqual(cols,values[1])
                self.assertEqual(row['products'],values)
                self.assertEqual(max(values),2**63-(16 if name=='bits' else 8)
                                 if suffix else 2**63)
        self.assertEqual([rows['limited-'+str(n)]['expected'] for n in (6,5,4)],
                         ['accept','ShapeMismatch/shape','AxisMissing/axis'])

    def test_proof_inputs(self):
        rows = {r['id']:r for r in self.files['scenarios'] if r['family']=='proof'}
        for key,row in rows.items():
            for field in ('expr','let','need','step','repeat','emit_count','extent'):
                tree = row.get(field)
                if isinstance(tree,list):
                    self.assertEqual(encode('expr',tree),pack('expr',tree),(key,field))
            for tree in row.get('lets',[]):
                self.assertEqual(encode('expr',tree),pack('expr',tree),key)
            if 'order' in row:
                first,last = (rows[k] for k in row['order'])
                self.assertEqual(row['expected'],first['expected'])
                self.assertLessEqual(first['phases']['expected'],last['phases']['expected'])
            if 'subject' in row:
                self.assertIn(row['subject'],rows)
        for key in ('bits-start','bits-count','bits-negative-field','bits-negative-start',
                    'bits-negative-count','bits-wide','bits-empty','bits-first','bits-second'):
            for suffix in ('','-ok'):
                row = rows[key+suffix]
                x,start,count = [arg[1] for arg in row['expr'][1:]]
                checks = [(x<0,'NegativeBitField'),(start<0,'NegativeBitStart'),
                          (count<0,'NegativeBitCount'),(start>=64,'BitStartOutside'),
                          (count>64-start,'BitCountOutside')]
                expected = next((name for bad,name in checks if bad),'accept')
                self.assertEqual(row['expected'].split('/')[0],expected,key)
        for key in ('setting','item','range','at-low','at-high','stride','find','add','sub',
                    'mod-zero','mod-negative','exponent','power','extent','step','list',
                    'bits-start','bits-count','bits-negative-field','bits-negative-start',
                    'bits-negative-count','bits-wide','bits-empty','bits-child-add','bits-child-mod'):
            for site in ('repeat','emit','reduction'):
                self.assertEqual(rows[key+'-'+site]['expected'],rows[key]['expected'])
            for suffix in ('-skip','-stop','-empty','-ok'):
                self.assertEqual(rows[key+suffix]['expected'],'accept')

    def test_small_proofs(self):
        from itertools import product
        rows = {r['id']:r for r in self.files['scenarios'] if r['family']=='proof'}
        for key in ('ba','ba-at','ba-map','ba-keep','ba-nested','ba-index','ab'):
            for a,b in product(range(2),repeat=2):
                row = rows[f'{key}-{a}{b}']
                expected = ('PortMismatch/count' if a else
                            'LimitExceeded/count or length' if b else 'accept')
                self.assertEqual(row['expected'],expected,row['id'])
        for h,n in product(range(4),repeat=2):
            row = rows[f'hn-{h}{n}']
            expected = {(1,2):'LimitExceeded/count or length',(2,1):'DefinitionInvalid/rule'}
            self.assertEqual(row['expected'],expected.get((h,n),'accept'),row['id'])
        for width in (1,2,4,8,64):
            row = rows[f'tree-{width}']
            entries = 1
            for _ in range(width):
                entries = 1+2*entries
            self.assertEqual(row['full_case_entries'],entries)
            self.assertEqual(row['expected'],'accept' if entries<=1048576
                             else 'LimitExceeded/definition proof')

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

    def test_unambiguous_answers(self):
        import json
        seen = {}
        for row in self.all_cases:
            inputs = {k:v for k,v in row.items() if k not in
                      ('id','also','name','reason','phase','controls','rule','site','defects')}
            key = json.dumps(inputs,sort_keys=True)
            answer = (row.get('phase'),row['name'],row['reason'])
            self.assertEqual(seen.setdefault(key,answer),answer,row['id'])

    def test_chain_cuts(self):
        # Storage §8 includes the operation ID in the row window.
        # These neighbouring chains straddle the shared-row threshold.
        graphs = {g['id']:g for g in self.files['graphs']}
        for fan,ends in [(6,[19,275,300]),(7,[23,279,300]),(8,[26,282,300])]:
            self.assertEqual(graphs[f'chain-300-{fan}']['ends']['air-rows'],ends)

    def test_leaf_ends(self):
        from verify import split_object
        from itertools import accumulate
        pool = {r['id']:r for r in self.files['objects']}
        def parts(key,kind):
            obj = pool[key]
            self.assertEqual(obj['kind'],kind)
            return split_object(kind,bytes.fromhex(obj['hex']))
        def integer(data):
            num = 0
            for i,b in enumerate(data):
                num |= (b&127) << (7*i)
                if b<128:
                    return num
            self.fail('truncated count')
        def leaves(kind,key,height):
            if height:
                for entry in parts(key,'air-list')[1:]:
                    children = list(leaves(kind,entry[:32].hex(),height-1))
                    self.assertEqual(sum(children),integer(entry[32:]))
                    yield from children
            else:
                page = parts(key,kind)
                yield len(page) if kind=='air-gaps' else integer(page[1 if kind=='air-parameters' else 4])
        for g in self.files['graphs']:
            head = parts(g['stored'],'air-region')
            for kind,index in [('air-parameters',4),('air-rows',7),('air-gaps',9)]:
                tree = head[index]
                expected = [] if tree==b'\0' else list(accumulate(leaves(kind,tree[1:33].hex(),tree[0])))
                self.assertEqual(g['ends'][kind],expected,g['id']+' '+kind)

    def test_packed_faults(self):
        # Independently inspect both digests and every digit, even on an invalid word.
        for row in self.files['refusals']:
            if row.get('stage')!='packed_layout':
                continue
            layout = bytes.fromhex(row['hex'])
            stored = bytes.fromhex(row['stored'])
            upper,rank,size,kind,base,count,word,first,start,sign = layout[-74:-64]
            self.assertEqual((rank,kind,count,word,first,start,sign),(1,1,2,11,0,0,0))
            digits = bytes(d for b in stored for d in (b%3,(b//3)%3))
            faults = [('record',base!=3),('size',len(stored)!=(size+1)//2),
                      ('stored',digest(stored)!=layout[-64:-32]),
                      ('word',any(b>=9 for b in stored)),('filling',any(digits[size:])),
                      ('range',any(d>upper for d in digits[:size])),
                      ('logical',digest(digits[:size])!=layout[-32:])]
            self.assertEqual([k for k,bad in faults if bad],row['id'].split('-')[1:])

    def test_reader_sequences(self):
        from verify import table_check
        roots = {r['root']:r for r in self.files['retries']}
        pool = {r['id'] for r in self.files['objects']}
        orders = set()
        for row in self.files['scenarios']:
            if row['test']!='shared cast child in one reader':
                continue
            req = row['requests']
            self.assertTrue(all(isinstance(r,dict) for r in req))
            self.assertEqual([r['fresh'] for r in req],row['expected'])
            for r in req:
                fixture = roots[r['root']]
                self.assertEqual(r,{k:fixture[k] for k in r})
                if r['mode']=='stored':
                    self.assertIn(fixture['stored'],fixture['objects'])
                    self.assertTrue(set(fixture['objects'])<=pool)
                else:
                    self.assertIsNone(table_check(bytes.fromhex(fixture['exchange'])))
            bad = [r for r in req if r['fresh']!='accept']
            self.assertEqual(len({r['child'] for r in bad}),1)
            self.assertGreaterEqual(len({r['root'] for r in bad}),2)
            modes = tuple(r['mode'] for r in bad)
            middle = any(r['fresh']=='accept' for r in req[1:-1])
            orders.add((modes,middle))
        for modes in [('direct','direct','stored'),('stored','direct','direct')]:
            for middle in (False,True):
                self.assertIn((modes,middle),orders)

    def test_split_counts(self):
        rows = {(r['requested'],r['declared'],r['site']):r for r in self.files['scenarios']
                if r['family']=='split'}
        for want in [0,1,2,3,65536,65537]:
            for got in [0,1,2,3,65536,65537]:
                for site in ('used','unused','untaken','record'):
                    r = rows[want,got,site]
                    expected = ('LimitExceeded/count or length' if got>65536 else
                                'accept' if want==got and want>0 else 'PortMismatch/count')
                    self.assertEqual(r['expected'],expected)
                    if site=='record':
                        from wire import frame, u64
                        self.assertEqual(r['prefix'],u64(got).hex())
                        self.assertEqual(bytes.fromhex(r['repeat'])[8:],pack('port',r['result']))
                        if got<=3:
                            parts = [bytes.fromhex(b) if b is not None else
                                     bytes.fromhex(r['prefix']+r['repeat']*got) for b in r['fields']]
                            self.assertEqual(frame(parts).hex(),r['hex'])

    def test_storage_counts(self):
        from wire import STORAGE
        rows = {r['id']:r for r in self.files['counts'] if r['type']=='storage'}
        for path,cap in [('air-region.parameter_count',65536),('air-parameters.entries',256),
                         ('air-parameters.types',256),('air-rows.row.results',65536)]:
            for i in (0,1,cap,cap+1):
                self.assertEqual(rows[f'{path}.{i}']['within_upper_bound'],i<=cap)
        paths = {key.rsplit('.',1)[0] for key in rows}
        for section in ['object','payload']:
            for key,desc in STORAGE[section].items():
                if isinstance(desc,dict) and key not in ('learning_links','site'):
                    for field in desc['fields']:
                        if ': many ' in field:
                            self.assertIn(key+'.'+field.split(':')[0],paths)
        self.assertIn('packed_layout.shape',paths)

    def test_precedence_controls(self):
        cases = {r['id']:r for r in self.all_cases}
        for name in ('short-before-field-count','dangling-before-cycle','cycle-before-surplus',
                     'page-surplus-before-dictionary','meaning-surplus-before-meaning',
                     'meaning-surplus-before-dependency','cut-before-row-tree',
                     'writer-spelling-before-duplicate','writer-duplicate-before-limit'):
            self.assertIn(name,cases.keys(),name)
        for r in cases.values():
            if 'also' in r:
                a,b = [cases[k] for k in r['controls']]
                self.assertEqual((a['name'],a['reason']),(r['name'],r['reason']),r['id'])
                self.assertEqual(b['name']+'/'+b['reason'],r['also'],r['id'])
                for c in (a,b):
                    self.assertNotIn('also',c)
                    if 'hex' in r:
                        self.assertNotEqual((r['hex'],r.get('stored')),(c.get('hex'),c.get('stored')),r['id'])
                    if 'stored' in r and r['schema']=='storage' and 'hex' not in r:
                        self.assertNotEqual((r['stored'],r['objects'],r['root'],r.get('replace')),
                                            (c['stored'],c['objects'],c['root'],c.get('replace')),r['id'])

    def test_depth_inputs(self):
        records = {(r['type'],r['depth']):r for r in self.files['depth']}
        for typ in ('type','dim','expr','expr_type','constraint','region'):
            for k in (64,65):
                r = records[typ,k]
                self.assertEqual(r['expected'],'accept' if k==64 else
                                 'LimitExceeded/'+('nesting' if typ=='region' else 'count or length'))
                if typ=='region':
                    from verify import table_check
                    self.assertIsNone(table_check(bytes.fromhex(r['exchange'])))
                else:
                    self.assertEqual(pack(typ,r['value']).hex(),r['hex'])

    def test_observing_loops(self):
        from generate import graphs
        from records import SCHEMA, identity
        gs = dict(graphs())
        for op in ('scan','while'):
            row, = gs[op+'-observes'].rows
            self.assertFalse(row.respects)
            self.assertTrue(all(c.view!=c.root for c in row.children))
            def view(digests):
                return identity('view_node',[SCHEMA,'nan-canonical/1','nan-as-a-fact/1',
                                *row.value[1:4],digests,row.value[-1]])
            self.assertEqual(row.view,view([c.root for c in row.children]))
            self.assertNotEqual(row.view,view([c.view for c in row.children]))

    def test_refusal_vocabulary(self):
        from rules import Rule
        from wire import SPEC, STORAGE
        def check(spec,answer,phase):
            allowed = {r['name']+'/'+r['reason'] for r in spec['refusal'] if r.get('phase')==phase}
            self.assertIn(answer,allowed,(answer,phase))
        for r in self.files['refusals']:
            check(SPEC if r['schema']=='air' else STORAGE,r['name']+'/'+r['reason'],r.get('phase'))
        for r in self.files['scenarios']:
            if r['family']=='reader' and isinstance(r['expected'],list):
                for answer in r['expected']:
                    if answer!='accept':
                        check(SPEC,answer,5)
        for r in self.files['retries']:
            if r['fresh']!='accept':
                check(SPEC,r['fresh'],5)
        for family in ('depth','structure','widths','counts','elements','opaque','scenarios'):
            for r in self.files[family]:
                for key in ('expected','answer','literal','dependencies','transposed','wrong_numbering','admission'):
                    answer = r.get(key)
                    if not isinstance(answer,str) or '/' not in answer:
                        continue
                    self.assertIsInstance(answer,Rule)
                    if family=='widths' and r['type']=='n':
                        check(STORAGE,answer,None)
                    else:
                        if family=='scenarios':
                            phase = r['phases'][key]
                        elif family=='elements' or (family=='depth' and r['type']=='region'):
                            phase = 5
                        elif family=='opaque':
                            phase = 4
                        else:
                            phase = 2
                        check(SPEC,answer,phase)

    def test_storage_competitors(self):
        from verify import split_object
        cases = {r['id']:r for r in self.all_cases}
        pool = {r['id']:(r['kind'],bytes.fromhex(r['hex'])) for r in self.files['objects']}
        for key in ('page-surplus-before-dictionary','row-surplus-before-row-dictionary',
                    'meaning-surplus-before-meaning','meaning-surplus-before-dependency',
                    'flag-before-aux-surplus'):
            r = cases[key]
            a,b = (cases[k] for k in r['controls'])
            if key=='flag-before-aux-surplus':
                a,b = b,a
            # Recover the object with the second fault alone by removing
            # exactly the surplus byte. A different object cannot witness it.
            first,second = [{pool[h] for h in c['objects']} for c in (a,b)]
            matches = [(kind,data) for kind,data in (pool[h] for h in r['objects'])
                       if data.endswith(b'\0') and (kind,data[:-1]) in second and
                       (kind,data) not in first]
            self.assertEqual(len(matches),1,key)
            kind,data = matches[0]
            parts = split_object(kind,data[:-1])
            if key.startswith('page-'):
                from storage import t
                from generate import graphs
                first_type = t(encode('type',dict(graphs())['emit-first'].params[0].port[0]))
                self.assertEqual(parts[0][0],5)
                self.assertTrue(parts[0][1:].startswith(first_type))
                self.assertTrue(parts[0].endswith(first_type))
            elif key.startswith('row-'):
                self.assertEqual(parts[0][1:33],parts[0][-32:])
            elif key.endswith('-meaning'):
                self.assertEqual(parts[1],b'\0')
            elif key.endswith('-dependency'):
                self.assertEqual(parts[2],b'\0')
            else:
                self.assertEqual(parts[-1][-2],2)
        for key,cut,wrong in [('cut',True,False),('row-tree',False,True),
                              ('cut-before-row-tree',True,True)]:
            kind,head = pool[cases[key]['stored']]
            # The good row total is four. Read the deliberately wrong total
            # before the strict splitter checks it.
            tree = head[-68:-34]
            self.assertEqual(tree[-1],4+wrong)
            self.assertEqual(tree[0],int(cut))
            if cut:
                items = split_object(*pool[tree[1:33].hex()])
                self.assertEqual([part[-1] for part in items[1:]],[1,3])

    def test_check_order_boundaries(self):
        cases = {r['id']:r for r in self.all_cases}
        for key in ('head-id-before-header','aux-header-before-kind','kind-before-flag',
                    'child-summary-before-strict','flag-before-child-summary',
                    'tree-before-language','language-before-summary',
                    'manifest-profile-before-generation','manifest-order-before-open',
                    'writer-limit-before-row','writer-spelling-before-duplicate',
                    'field-before-spelling','bad-region-before-reset'):
            self.assertIn(key,cases.keys())
        for r in cases.values():
            if 'stage' in r and 'also' in r:
                self.assertEqual(r['defects'],[cases[x]['defects'][0] for x in r['controls']])
                self.assertEqual(len(set(r['defects'])),2)

    def test_length_phase_by_condition(self):
        seen = set()
        for r in self.files['scenarios']:
            group,test = r['family'],r['test']
            if group=='G2-5':
                phase = 5 if test in ('positions(K)','extent(K)') else 4
            elif (group=='G2-6' and 'both' in test) or test=='export prefix length':
                phase = 4
            elif test in ('unused positions(K)','two independent fresh producers for M'):
                phase = 5
            elif group=='G2-12' and test=='fresh range' and r['low']==3:
                phase = 4
            elif group=='G2-12' and test=='fresh range' and r['high']=='N=1':
                phase = 5
            else:
                continue
            seen.add((r['expected'],phase))
            with self.subTest(group=group,test=test,phase=phase):
                self.assertEqual(r['phases']['expected'],phase)
        self.assertEqual(seen,{('ShapeMismatch/'+reason,p) for p in (4,5)
                              for reason in ('unbound length','multiple length sources','empty range')})

    def test_source_priority_both_orders(self):
        # Read source counts from the exchange bytes, independently of the writer.
        def items(buf):
            pos = 8
            for _ in range(int.from_bytes(buf[:8],'little')):
                size = int.from_bytes(buf[pos:pos+8],'little')
                pos += 8
                yield buf[pos:pos+size]
                pos += size
            self.assertEqual(pos,len(buf))
        found = {}
        for r in self.files['refusals']:
            if r.get('phase')!=4 or r.get('type')!='exchange':
                continue
            table = list(items(bytes.fromhex(r['hex'])))[3]
            for entry in items(table):
                tag,_,record = items(entry)
                if tag[:4]!=bytes(4):
                    continue
                signature = list(items(record))[4]
                lengths = list(items(signature))[4]
                slots = [list(items(slot)) for slot in items(lengths)]
                if len(slots)!=2:
                    continue
                for i,sources in enumerate(slots):
                    for j,src in enumerate(sources):
                        self.assertEqual(src,pack('source',['operand' if j==0 else 'result',0,[i]]))
                counts = tuple(map(len,slots))
                found[counts] = r['id']
                self.assertEqual(r['reason'],'unbound length' if 0 in counts else 'multiple length sources')
        self.assertTrue({(0,1),(1,2),(0,2),(1,0),(2,1),(2,0)}<=found.keys(),found)

    def test_competing_inputs(self):
        cases = {r['id']:r for r in self.all_cases}
        def fields(site,i):
            return cases[f'precedence-{site}-{i}']['input']
        self.assertEqual(fields('constraint',0)['constraints'],
                         [['within',['literal',1],[['literal',3],['literal',2]]]])
        self.assertEqual(fields('scope',5)['range'],[['literal',3],['literal',-1]])
        self.assertEqual(fields('setting',5)['operation'],'extent')
        self.assertEqual(fields('setting',5)['settings'],[['length',['literal',-1]]])
        self.assertEqual(fields('setting',5)['instance'],0)
        self.assertEqual(len(fields('setting',0)['settings']),2)
        self.assertEqual(len(fields('setting',4)['settings']),2)
        for site in ('map','scan'):
            r = fields(site,2)
            a,b,c = r['slices']
            self.assertEqual((a[1],len(b),c[1]),(2,1,3))
            self.assertEqual(r['axis'],1)
        self.assertEqual(fields('map',0)['sliced'],0)
        self.assertEqual(fields('scan',0)['sequences'],0)
        self.assertGreater(fields('scan',0)['carries'],len(fields('scan',0)['operands']))

    def test_staged_controls(self):
        from precedence import constraint_checks, scope_checks, setting_checks, loop_checks
        checks = dict(constraint=constraint_checks,entry=constraint_checks,premise=constraint_checks,
                      scope=scope_checks,setting=setting_checks,map=loop_checks,scan=loop_checks)
        rows = {r['id']:r for r in self.all_cases}
        for row in rows.values():
            if 'input' not in row:
                continue
            self.assertIn('defects',row)
            fields = row['input']
            expected = [row['name']+'/'+row['reason']]
            if 'also' in row:
                controls = [rows[x] for x in row['controls']]
                for single in controls:
                    self.assertNotEqual(single['input'],fields)
                    self.assertEqual(single['stage'],row['stage'])
                expected.append(row['also'])
            check = checks.get(row['stage'])
            if check:
                faults = list(check(fields))
                self.assertEqual([r for _,r in faults],expected,row['id'])
                self.assertEqual([k for k,_ in faults],row['defects'])
                self.assertEqual(faults[0][1].phase,row['phase'])

    def test_reader_constraint_order(self):
        rows = {r['id']:r for r in self.all_cases}
        pair = rows['precedence-constraint-2']
        wire = [pack('constraint',c) for c in pair['input']['constraints']]
        self.assertEqual(wire,sorted(set(wire)))
        self.assertEqual(pair['reason'],'shape')
        self.assertEqual(pair['also'],'ShapeMismatch/empty range')
        self.assertEqual(rows['precedence-constraint-0']['reason'],'empty range')

    def test_graph_order(self):
        from precedence import graph_checks
        for r in self.files['refusals']:
            if 'edges' not in r:
                continue
            answers = list(graph_checks(r['nodes'],r['edges'],r['root'],r['schema']=='storage'))
            expected = [r['name']+'/'+r['reason']]
            if 'also' in r:
                expected.append(r['also'])
            self.assertEqual(answers,expected,r['id'])

    def test_row_operand_before_domain(self):
        cases = {r['id']:r for r in self.all_cases}
        for key in ('control-row-10-b','control-row-11-a','precedence-row-10','precedence-row-11'):
            row = cases[key]['input']
            element = row['operand 0 numeric element']
            self.assertIn(element,('f16','bf16','f32','f64'))
            self.assertEqual(row['operand 0 floor required f32'],'f32')
            self.assertNotIn(element,row['operand 0 domain'])

    def test_child_range_competitors(self):
        cases = {r['id']:r for r in self.all_cases}
        for key,want in [('control-child-entry-1-a',(True,False)),
                         ('control-child-entry-1-b',(False,True)),
                         ('precedence-child-entry-1',(True,True))]:
            row = cases[key]['input']
            self.assertEqual(row['constraint'],['within',['length',0],[['literal',3],['length',1]]])
            x,n = row['bindings']
            self.assertEqual((3>n,x is not None and not 3<=x<=n),want)

    def test_generator_rejects_masked_faults(self):
        from audit_doubles import audit
        import json
        files = self.files
        self.assertEqual(audit(files),36)
        changed = {'refusals':json.loads(json.dumps(self.all_cases))}
        cases = {r['id']:r for r in changed['refusals']}
        for key in ('control-row-10-b','control-row-11-a','precedence-row-10','precedence-row-11'):
            cases[key]['input']['operand 0 numeric element'] = 'bool'
        cases['precedence-child-entry-1']['input'] = dict(cases['precedence-child-entry-0']['input'])
        cases['precedence-child-entry-1']['input'].update({
            'premise 0 product factors':[1,1], 'outer comparison sides':[2,3]})
        with self.assertRaises(ValueError) as caught:
            audit(changed)
        for key in ('precedence-row-10','precedence-row-11','precedence-child-entry-1'):
            self.assertIn(key,str(caught.exception))

    def test_replay_bad_bytes_and_root(self):
        from audit_doubles import audit
        from wire import frame,u64
        rows = {r['id']:r.copy() for r in self.files['refusals']}
        rows['bad-set-width']['hex'] = frame([b'x',u64(1)]).hex()
        region = bytes.fromhex(rows['bad-region']['hex'])
        rows['bad-region']['hex'] = (region[:-16]+u64(380)+region[-8:]).hex()

        with self.assertRaises(ValueError) as caught:
            audit({**self.files,'refusals':list(rows.values())})
        self.assertIn('2 of 36',str(caught.exception))
        for key in ('width-before-duplicate','bad-region-before-reset'):
            self.assertIn(key,str(caught.exception))
        from audit_storage import worked_reference
        from verify import R
        pool = {o['id']:(o['kind'],bytes.fromhex(o['hex'])) for o in self.files['objects']}
        ref = worked_reference(pool)
        cases = {r['id']:r for r in self.all_cases}
        row = cases['summary-before-root']
        wrong = diagnose(row|dict(root='0x'+'12'*32),pool,ref)
        correct = diagnose(row|dict(root=cases[row['controls'][0]]['root']),pool,ref)
        self.assertEqual(wrong.failures[:-1],correct.failures)
        self.assertEqual(wrong.failures[-1][1:],('storage',None,R.root.name,R.root.reason))

    def test_generator_rule_changes_fail_replay(self):
        import precedence
        from unittest.mock import patch
        from types import SimpleNamespace
        from audit_doubles import audit
        from refusals import rejected
        from rules import R
        for key,bad in [('use_empty',R.signature_empty),('setting',R.role),('duplicate',R.order)]:
            with self.subTest(key=key):
                changes = SimpleNamespace(**(vars(R)|{key:bad}))
                rows = dict(refusals=[],objects=[],graphs=[])
                with patch.object(precedence,'R',changes):
                    for name,answers,fields in precedence.cases():
                        if fields['stage'] in ('scope','map','scan','writer'):
                            rejected(rows,name,*answers,**fields)
                    singles = [r for r in rows['refusals'] if 'also' not in r]
                    self.assertTrue(any(diagnose(r,{},{}).first[1:]!=(
                        r['schema'],r['phase'],r['name'],r['reason']) for r in singles))
                    with self.assertRaises(ValueError):
                        audit(rows)

    def test_replay_earlier_faults_and_valid_controls(self):
        import json
        from audit_doubles import audit
        from audit_storage import object_id, worked_reference
        from rules import R
        from verify import split
        files = self.files
        cases = {r['id']:r for r in self.all_cases}
        pool = {o['id']:o for o in files['objects']}

        objects = {k:(v['kind'],bytes.fromhex(v['hex'])) for k,v in pool.items()}
        reference = worked_reference(objects)

        def must_fail(key,change,first,extra=()):
            with self.subTest(key=key):
                double = next(r for r in cases.values() if 'also' in r and
                              (key==r['id'] or key in r['controls']))
                triple = {k:json.loads(json.dumps(cases[k])) for k in [double['id'],*double['controls']]}
                change(triple[key])
                if first!='outside fixture':
                    updated = objects|{o['id']:(o['kind'],bytes.fromhex(o['hex'])) for o in extra}
                    result = diagnose(triple[key],updated,reference)
                    if first is None:
                        self.assertIsNone(result.first)
                    else:
                        self.assertEqual(result.first[1:],(first.schema,first.phase,first.name,first.reason))
                with self.assertRaises(ValueError):
                    audit(dict(refusals=list(triple.values())))

        def product(row):
            v = row['input']
            expr = v['settings'][0][1] if 'settings' in v else v['axis 3 without conditioned equality']
            expr[1] = ['literal',2]
        for key in ('control-port-5-b','precedence-port-5','precedence-port-6','precedence-setting-4'):
            must_fail(key,product,{'control-port-5-b':None,'precedence-port-5':R.product,
                                   'precedence-port-6':R.shape,'precedence-setting-4':R.shape}[key])
        for key,field,x,answer in [('control-index-0-b','operand rank required 2',3,None),
                            ('precedence-definition-4','sources for M',2,R.signature_multiple),
                            ('precedence-row-11','result 0 role','metric',R.role),
                            ('precedence-region-fields-2','parameter 0 role','objective',R.role),
                            ('precedence-port-2','parameter constructor','term',R.operation)]:
            must_fail(key,lambda r:r['input'].update({field:x}),answer)

        def corrupt(row):
            data = bytearray.fromhex(row['hex'])
            # Skip region framing, schema field, parameter list and port framing.
            at = 8+8+32+8+16+16
            self.assertEqual(data[at:at+4],split(split(split(data)[1])[0])[0][:4])
            data[at:at+4] = b'\xff'*4
            row['hex'] = data.hex()
        for key in ('bad-region-before-reset','reset-repeats-start'):
            must_fail(key,corrupt,R.tag)
        def sign(row):
            data = bytearray.fromhex(row['hex'])
            data[23] = 2
            row['hex'] = data.hex()
        from audit_doubles import layout_checks
        broken = dict(cases['layout-word-filling'])
        sign(broken)
        self.assertEqual(next(layout_checks(broken)),('lower bound sign',R.layout_record))
        must_fail('layout-word-filling',sign,'outside fixture')

        key = 'summary-before-root'
        old = cases[key]['stored']
        data = bytes.fromhex(pool[old]['hex'])
        self.assertTrue(data[39]&128 and data[40]<128)
        data = data[:40]+bytes([data[40]|128,0])+data[41:]
        new = object_id('air-region',data)
        def overlong(row):
            row['stored'] = new
            row['objects'] = sorted(set(row['objects'])-{old}|{new})
        must_fail(key,overlong,R.number,[dict(id=new,kind='air-region',hex=data.hex())])
        def missing(row):
            from audit_storage import HEAD, expand
            # Follow the first operation to its body dependency.
            rows = reference[HEAD][1][3]
            op = expand(reference,rows)[0][0][0]
            meaning = reference[op][1][1]
            dependency, = reference[meaning][1][1]
            row['objects'].remove(dependency[1])
        must_fail(key,missing,R.missing_object)
        correct = cases['summary']['root']
        must_fail(key,lambda r:r.update(root=correct,base='emit-last'),'outside fixture')

    def test_all_worked_dependencies_and_valid_root(self):
        from audit_storage import HEAD, ROOT, worked_reference
        from rules import R
        pool = {o['id']:(o['kind'],bytes.fromhex(o['hex'])) for o in self.files['objects']}
        reference = worked_reference(pool)
        row = dict(stored=HEAD,base='emit-first',root='0x'+ROOT,objects=sorted(reference))
        self.assertIsNone(diagnose(row,pool,reference).first)
        for key in reference:
            missing = row|dict(objects=sorted(set(reference)-{key}))
            answer = diagnose(missing,pool,reference)
            self.assertEqual(answer.first[1:],('storage',None,R.missing_object.name,R.missing_object.reason),key)
            self.assertEqual(len(answer.failures),1,key)

    def test_additional_stage_boundaries(self):
        from rules import R
        rows = {r['id']:r for r in self.all_cases}
        for key,field,value,rule in [
                ('precedence-port-5','axis 3 without conditioned equality',['length',3],R.dangling),
                ('precedence-definition-5','fresh Q range',[-1,2],R.signature_shape),
                ('precedence-declarations-0','declaration 0 range',[-1,2],R.shape),
                ('precedence-region-1','map 0 constant type','Key',R.key),
                ('precedence-switch-0','child length M bindings',2,R.row_multiple)]:
            with self.subTest(key=key):
                row = rows[key]
                changed = row|{'input':row['input']|{field:value}}
                first = diagnose(changed,{},{}).first
                self.assertEqual(first[0],field)
                self.assertEqual(first[1:],(rule.schema,rule.phase,rule.name,rule.reason))

    def test_definition_port_phases(self):
        from audit_air import exchange
        from rules import R
        rows = {r['id']:r for r in self.files['refusals']}
        for case,answer in [('unit',R.signature_unit),('type',R.signature_operation),
                            ('role',R.signature_role),('name',R.signature_role),
                            ('length',R.signature_dangling),('floor',R.signature_floor),
                            ('divisor',R.signature_shape)]:
            row = rows['signature-'+case]
            actual, = exchange(bytes.fromhex(row['hex']))
            self.assertEqual((actual.phase,actual.name,actual.reason),(4,answer.name,answer.reason))
            self.assertEqual((row['phase'],row['name'],row['reason']),(4,answer.name,answer.reason))
        for key in ('zero','over','disagrees'):
            row = rows['definition-count-'+key]
            repeated,emitted = row['submitted']['result'][2][1],row['submitted']['emit'][1]
            self.assertTrue(repeated==0 or repeated>65536 or repeated!=emitted)
            self.assertEqual((row['phase'],row['name'],row['reason']),(4,'PortMismatch','count'))
        for row in self.files['scenarios']:
            if row['family']=='split' and row['expected']==R.count:
                self.assertEqual(row['phases']['expected'],5)
            if row['family']=='view' and row['expected']!='accept':
                self.assertEqual(row['phases']['expected'],4)
                self.assertEqual(row['expected'],R.rule)

    def test_transposed_writer_conditions_before_import(self):
        # Import both paths in a fresh interpreter, changing only the
        # writer's assignment of two different signature conditions.
        import subprocess
        import sys
        from pathlib import Path
        code = """
import sys
from pathlib import Path
from types import ModuleType
sys.path.insert(0,str(Path.cwd()))
source = Path('rules.py').read_text()
for key in ('signature_unit','signature_floor'):
    assert source.count(repr(key))==1
source = source.replace("'signature_unit'", "'swap'").replace(
    "'signature_floor'", "'signature_unit'").replace("'swap'", "'signature_floor'")
sys.modules['rules'] = rules = ModuleType('rules')
exec(compile(source,'rules.py','exec'),vars(rules))
assert 'verify' not in sys.modules
from generate import build
try:
    build()
except ValueError as exc:
    assert 'signature-unit-before-type' in str(exc) and 'signature-floor-before-divisor' in str(exc), exc
else:
    raise AssertionError('The replay accepted transposed signature conditions')
"""
        subprocess.run([sys.executable,'-I','-c',code],cwd=Path(__file__).parent,check=True)

    def test_refuse_substitute_signature_control(self):
        from audit_doubles import audit
        rows = {r['id']:dict(r) for r in self.files['refusals']}
        pair = rows['signature-role-before-length']
        pair['controls'] = ['signature-name',pair['controls'][1]]
        with self.assertRaisesRegex(ValueError,'signature-role-before-length'):
            audit({**self.files,'refusals':list(rows.values())})

    def test_pending_is_not_evidence(self):
        import tomllib
        from audit_doubles import validate
        from generate import SEED
        pending = {p['id']:p for p in self.files['J-pending']}
        kept = {r['id'] for r in self.files['refusals']}
        self.assertFalse(kept.intersection(pending))
        self.assertEqual((len(kept),len(pending)),(180,456))
        for rows,counts in [(self.files['refusals'],(36,39,10)),
                            ([p['case'] for p in pending.values()],(162,372,372))]:
            self.assertEqual(tuple(sum(k in r for r in rows) for k in ('also','stage','input')),counts)
        sources = {d.name:(d/'v1.toml').read_text().splitlines() for d in (AIR,STORE)}
        for key,p in pending.items():
            with self.subTest(key=key):
                r = p['case']
                self.assertEqual(key,r['id'])
                self.assertEqual(p['status'],'not yet validated')
                self.assertEqual(p['seed'],SEED)
                self.assertIn('generate.py --write',p['generator'])
                self.assertTrue(p['readme'])
                for ref in p['readme']:
                    self.assertRegex(ref,r'^air-(se3|storage)/README[.]md:[0-9,-]+$')
                with self.assertRaises(ValueError):
                    validate(r)
                controls = [pending[c]['case'] for c in r.get('controls',[])]
                answers = p['expected']
                self.assertEqual(len(answers),2 if 'also' in r else 1)
                self.assertEqual(bool(controls),'also' in r)
                checks = [(r,answers[0])]
                if controls:
                    checks.extend(zip(controls,answers,strict=True))
                for case,answer in checks:
                    name = 'air-se3' if case['schema']=='air' else 'air-storage'
                    self.assertEqual(answer['schema'],case['schema'])
                    path,span = answer['source'].split(':')
                    self.assertEqual(path,name+'/v1.toml')
                    lo,hi = map(int,span.split('-'))
                    rule, = tomllib.loads('\n'.join(sources[name][lo-1:hi]))['refusal']
                    self.assertIn('when',rule)
                    for field in ('name','reason','phase'):
                        self.assertEqual(answer[field],case.get(field))
                        self.assertEqual(answer[field],rule.get(field))

    def test_all_stages_require_locations(self):
        from audit_doubles import validate
        for row in self.all_cases:
            if 'stage' in row:
                self.assertIn('defects',row)
                with self.subTest(key=row['id']),self.assertRaises(ValueError):
                    validate({k:v for k,v in row.items() if k!='defects'})

    def test_unsupported_shapes_fail_closed(self):
        import json
        from audit_doubles import validate
        rows = {r['id']:r for r in self.all_cases}
        def copy_row(key):
            return json.loads(json.dumps(rows[key]))
        def rejected(key,edits):
            for path,value in edits:
                with self.subTest(key=key,path=path,value=value):
                    r = copy_row(key)
                    v = r['input']
                    for k in path[:-1]:
                        v = v[k]
                    v[path[-1]] = value
                    with self.assertRaises(ValueError):
                        validate(r)
        for key in ('control-child-entry-1-a','control-child-entry-1-b','precedence-child-entry-1'):
            rejected(key,[(('bindings',),[-1,2]),(('bindings',0),True),
                          (('constraint',1),['length',-2]),(('constraint',1),['length',0,0]),
                          (('constraint',2,0),['literal',2**70]),(('constraint',2,1),['length',1,0])])
        closed = ['add',['literal',1],['literal',2]]
        h = ['length',1]
        for key in ('writer-duplicate','writer-duplicate-before-limit'):
            rejected(key,[(('equal',),[['equal',closed,h],['equal',h,closed]])])
        for key in ('control-entry-0-a','precedence-entry-0'):
            rejected(key,[(('constraints',0,1),d) for d in (['length',3],['quotient',['length',3],1])])
        for key in ('control-setting-1-b','precedence-setting-1'):
            rejected(key,[(('settings',1,1),['quotient',['literal',1],0])])
        for op,start in [('map',0),('scan',1)]:
            r = copy_row(f'precedence-{op}-2')
            r['input']['slices'][0] = r['input']['operands'][start] = [2**62,2]
            with self.assertRaises(ValueError):
                validate(r)

    def test_control_ids_before_lookup(self):
        import json
        from audit_doubles import audit,validate
        from generate import lines,SEED
        from pending import separate
        cases = {r['id']:r for r in self.all_cases}
        for key in ('writer-spelling-before-duplicate','layout-record-size',
                    'precedence-scope-0','summary-before-root'):
            row = cases[key]
            a,b = row['controls']
            singles = [cases[a],cases[b]]
            data = lines([*singles,row])
            decoded = list(map(json.loads,data.splitlines()))
            self.assertEqual(decoded[-1]['controls'],[a,b])
            if row in self.files['refusals']:
                self.assertEqual(audit(dict(refusals=decoded)),1)
            for bad in ({a:0,b:0},(a,b),[a,a],[a],[a,b,b],[a,3],[a,[]],None):
                with self.subTest(key=key,bad=bad):
                    changed = row|dict(controls=bad)
                    with self.assertRaisesRegex(ValueError,'controls'):
                        separate({'refusals':[*singles,changed],'J-pending':[]},SEED)
                    if row in self.files['refusals']:
                        with self.assertRaisesRegex(ValueError,'controls'):
                            audit(dict(refusals=[*singles,changed]))
                        with self.assertRaisesRegex(ValueError,'controls'):
                            validate(changed)

    def test_replay_reference_types(self):
        from audit_doubles import audit
        rows = {r['id']:r for r in self.files['refusals']}
        double = rows['writer-spelling-before-duplicate']
        a,b = [rows[key] for key in double['controls']]
        for change in (dict(phase=2.0),dict(id=13),dict(id=[]),dict(controls=[])):
            with self.subTest(change=change),self.assertRaises(ValueError):
                audit(dict(refusals=[a,b,double|change]))
        for change in (dict(phase=2.0),dict(controls=[]),dict(id=b['id'])):
            with self.subTest(single=change),self.assertRaises(ValueError):
                audit(dict(refusals=[a|change,b,double]))
        with self.assertRaises(ValueError):
            audit({'refusals':[a,b,double],'J-pending':[dict(id=[])]})

    def test_generator_checks_serialized_controls(self):
        import generate
        from unittest.mock import patch
        original = generate.lines
        def swapped(rows):
            data = original(rows)
            return data.replace(b'["writer-spelling","writer-duplicate"]',
                                b'["writer-duplicate","writer-spelling"]')
        with patch.object(generate,'lines',swapped):
            with self.assertRaisesRegex(ValueError,'writer-spelling-before-duplicate'):
                generate.build()

    def test_region_call_depth(self):
        from audit_air import CALL
        from verify import split,tag
        nested, = [r for r in self.files['refusals'] if r['id']=='nesting']
        records = {r['depth']:r for r in self.files['depth'] if r['type']=='region'}
        self.assertEqual(nested['hex'],records[65]['exchange'])
        self.assertEqual((nested['phase'],nested['name'],nested['reason']),
                         (5,'LimitExceeded','nesting'))
        for depth,r in records.items():
            with self.subTest(depth=depth):
                _,_,root,table = split(bytes.fromhex(r['exchange']))
                entries = {(tag(k),h):split(data) for k,h,data in map(split,split(table))}
                # §10.5. Follow one call per child edge. The root is at zero.
                seen = set()
                while True:
                    self.assertNotIn(root,seen)
                    seen.add(root)
                    output, = split(entries[3,root][7])
                    kind,key,_ = split(split(output)[1])
                    if tag(kind)==1:
                        break
                    self.assertEqual(tag(kind),2)
                    node = entries[2,key]
                    self.assertEqual('0x'+node[1].hex(),CALL)
                    root, = split(node[4])
                self.assertEqual(len(seen)-1,depth)

    def test_constraint_length_depth(self):
        from verify import split,tag
        for r in self.files['depth']:
            if r['type']!='constraint':
                continue
            with self.subTest(depth=r['depth']):
                data = bytes.fromhex(r['hex'])
                wrappers = 0
                while tag(data)==3:
                    _,_,premises = split(data[4:])
                    data, = split(premises)
                    wrappers += 1
                # §13.4. The final constraint and its dimension count together.
                self.assertEqual(data,pack('constraint',['divisible',['length',0],2]))
                self.assertEqual(wrappers+2,r['depth'])

    def test_unregistered_definition_order(self):
        import re
        from verify import split,tag,table_check
        # §1.1. Match registrations by M, even for modified definitions.
        registered = {bytes.fromhex(h) for h in re.findall(
            r'^meaning \S+ (\w+) bytes',(AIR/'examples-v1.txt').read_text(),re.M)}
        self.assertEqual(len(registered),58)
        cases = {r['id']:r for f in ('refusals','graphs') for r in self.files[f]}
        early = {'definition-rule':'rule','definition-dependencies':'dependencies',
                 'definition-claim':'claim','definition-rule-before-dependencies':'rule',
                 'definition-dependencies-before-claim':'dependencies'}
        late = {'unapproved-promise':'NotApproved/promise','key-right':'NotApproved/key',
                'scan-observes':'accept','while-observes':'accept'}
        for key in [*early,*late]:
            with self.subTest(key=key):
                row = cases[key]
                data = bytes.fromhex(row.get('exchange') or row['hex'])
                # All entries are reachable. The non-registered M is used by
                # a node, so the phase-3 surplus refusal cannot apply.
                self.assertIsNone(table_check(data))
                table = split(data)[3]
                entries = [(tag(k),h,split(b)) for k,h,b in map(split,split(table))]
                unknown, = {h for k,h,_ in entries if k==0} - registered
                self.assertTrue(any(k==2 and node[1]==unknown for k,_,node in entries))
                if key in early:
                    self.assertEqual((row['phase'],row['name'],row['reason']),
                                     (4,'DefinitionInvalid',early[key]))
                else:
                    answer = row.get('expected') or row['name']+'/'+row['reason']
                    self.assertEqual((row['phase'],answer),(5,'Unsupported/operation'))
                    self.assertNotIn('inspect',row)
        built = {r['id']:r for r in self.files['definition-tests']}
        self.assertEqual(len(self.files['definition-tests']),len(late))
        self.assertEqual({k:r['expected'] for k,r in built.items()},late)
        for key,test in built.items():
            self.assertEqual(test['source'],'graphs' if late[key]=='accept' else 'refusals')
        for key in ('unapproved-promise','key-right'):
            self.assertEqual((built[key]['phase'],built[key]['rights'],built[key]['inspect']),
                             (6,[],'accept'))
