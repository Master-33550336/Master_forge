"""Check incomplete input and stale proof rejection before replay or proof execution."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import run
from ordered_proof import fixture, prove, source


class Replay(unittest.TestCase):
    def test_missing_refusal(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            vectors = root / 'schemas/air-se3/vectors'
            shutil.copytree(run.HERE.parents[1] / 'schemas/air-se3/vectors', vectors)
            refusals = vectors / 'refusals.jsonl'
            lines = refusals.read_bytes().splitlines(keepends=True)
            refusals.write_bytes(b''.join(line for line in lines if b'"id":"unknown-role"' not in line))
            tools = root / 'tools'
            for name in ('air-replay/run.py', 'air-se3-vectors/check.py'):
                (tools / name).parent.mkdir(parents=True)
                shutil.copyfile(run.HERE.parent / name, tools / name)
            result = subprocess.run([sys.executable, '-B', tools / 'air-replay/run.py',
                                     'examples', 'air', 'platform'], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(f'refusals.jsonl has {len(lines) - 1} rows. Expected {len(lines)}.', result.stderr)

    def test_changed_proof_or_reload(self):
        names = {'a': 'cond', 'b': 'roll'}
        lines = ['region 10 20 4 1 0 r0.0', 'row 0 a 2 p0 11,12',
                 'region 11 21 3 1 0 p0', 'row 0 b 2 p0 ', 'region 12 22 3 0 0 p1']
        original = fixture(lines, names, '10')
        self.assertEqual(original, '⟨0x20, 0x10, [.cond true false]⟩')
        vector = {'root': '0x20', 'stored': '10'}
        checked = {label: (original, vector) for label in ('emit-first', 'emit-last')}
        data = source(checked)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'Worked.lean'
            for old, new in [(b'0x20', b'0'), (b'[3,0,0] 1 1', b'[3,0,0] 0 0')]:
                path.write_bytes(data.replace(old, new, 1))
                with self.assertRaisesRegex(SystemExit, 'differs from the checked reload'):
                    prove(checked, path, 'lean')
            path.write_bytes(data)
            lines[1] = 'row 0 a 2 p0 12,11'
            checked['emit-first'] = fixture(lines, names, '10'), vector
            with self.assertRaisesRegex(SystemExit, 'differs from the checked reload'):
                prove(checked, path, 'lean')
