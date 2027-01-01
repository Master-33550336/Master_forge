"""Run through Python unittest with the pinned Lean installation, offline."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "check_workers.py"


class WorkerChecks(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()

    def check(self, area, expected, success):
        result = subprocess.run(
            [sys.executable, "-B", SCRIPT, area], cwd=self.root, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.assertEqual(result.returncode == 0, success, result.stdout)
        self.assertIn(expected, result.stdout)

    def test_empty_is_explicit(self):
        self.check("workers", "not checked: no tests yet", True)
        self.check("lean", "not checked: no Lake project", True)

    def test_both_workers(self):
        for area in ("import", "data"):
            worker = self.root / "workers" / area
            worker.mkdir(parents=True)
            test = worker / "test_example.py"
            source = "import unittest\nclass Cases(unittest.TestCase):\n    def test_one(self): "
            test.write_text(source + "self.fail('intentional failure')\n")
            self.check("workers", "intentional failure", False)
            test.write_text(source + "self.skipTest('control')\n")
            self.check("workers", "Worker test failed or skipped", False)
            test.write_text(source + "self.assertEqual(1, 1)\n")
            self.check("workers", "Ran 1 test", True)

    def test_nested_tests_with_a_passing_sibling(self):
        for area in ("import", "data"):
            with self.subTest(area=area):
                worker = self.root / "workers" / area
                nested = worker / "tests"
                nested.mkdir(parents=True)
                source = "import unittest\nclass Cases(unittest.TestCase):\n    def test_one(self): "
                (worker / "test_root.py").write_text(source + "pass\n")
                test = nested / "test_nested.py"
                test.write_text(source + "self.fail('nested failure')\n")
                self.check("workers", "nested failure", False)
                test.write_text(source + "pass\n")
                self.check("workers", "Ran 2 tests", True)

    def test_undiscoverable_file_with_a_passing_sibling(self):
        worker = self.root / "workers/import"
        worker.mkdir(parents=True)
        (worker / "test_ok.py").write_text(
            "import unittest\nclass Cases(unittest.TestCase):\n    def test_one(self): pass\n"
        )
        (worker / "test-invalid.py").write_text("raise AssertionError('must not be skipped')\n")
        self.check("workers", "Test file not discovered", False)

    def test_each_worker_test_must_be_collected(self):
        passing = "import unittest\nclass Good(unittest.TestCase):\n    def test_ok(self): pass\n"
        plain = "def test_answer(): assert 1 == 2\n"
        for area, name, source in [
            ("import", "test_mixed.py", passing + plain),
            ("import", "tests/test_nested.py", plain),
            ("data", "test_class.py", "class TestMore:\n    " + plain),
            ("data", "test_async.py", "async " + plain),
            ("data", "test_empty.py", "import unittest\n"),
            ("data", "other_test.py", plain),
            ("data", "test_filtered.py",
             passing + "def load_tests(loader, tests, pattern): return unittest.TestSuite()\n"),
            ("data", "test_shadowed.py", passing + "    def test_ok(self): pass\n"),
            ("data", "test_coroutine.py", passing + "    async def test_hidden(self): assert False\n"),
            ("data", "test_generator.py", passing + "    def test_gen(self): yield False\n"),
        ]:
            with self.subTest(area=area, name=name):
                root = self.root / "workers" / area
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                (root / "test_success.py").write_text(passing)
                path.write_text(source)
                try:
                    self.check("workers", name, False)
                finally:
                    path.unlink()
        self.check("workers", "Ran 1 test", True)

    def test_single_mixed_worker_file(self):
        path = self.root / "workers/data/test_both.py"
        path.parent.mkdir(parents=True)
        path.write_text(
            "import unittest\nclass Good(unittest.TestCase):\n    def test_ok(self): pass\n"
            "def test_answer(): assert 1 == 2\n"
        )
        self.check("workers", "test_answer", False)

    def test_concrete_inherited_cases(self):
        path = self.root / "workers/import/test_cases.py"
        path.parent.mkdir(parents=True)
        cases = (
            "import unittest\n"
            "class CheckResult:\n"
            "    def test_value(self): self.assertEqual(self.value, 1)\n"
            "class First(CheckResult, unittest.TestCase): value = 1\n"
            "class Second(CheckResult, unittest.TestCase):\n"
            "    value = 2\n"
        )
        for extra, reason in [
            ("def load_tests(loader, tests, pattern):\n"
             "    return loader.loadTestsFromTestCase(First)\n", "load_tests"),
            ("    def run(self, result): return result\n", "Second.test_value"),
            ("", "2 != 1"),
        ]:
            with self.subTest(reason=reason):
                path.write_text(cases + extra)
                self.check("workers", reason, False)
        path.write_text(cases.replace("value = 2", "value = 1"))
        self.check("workers", "Ran 2 tests", True)

    def test_factory_binding_beside_a_passing_case(self):
        path = self.root / "workers/import/test_cases.py"
        path.parent.mkdir(parents=True)
        source = (
            "import unittest\nclass Good(unittest.TestCase):\n    def test_ok(self): pass\n"
            "def check_sum(a, b, expected):\n"
            "    def check(): assert a + b == expected\n"
            "    return check\n"
        )
        for prefix in ("", "class TestMore:\n    "):
            with self.subTest(prefix=prefix):
                path.write_text(source + prefix + "test_zero = check_sum(0, 0, 1)\n")
                self.check("workers", "test_zero", False)

    def test_duplicate_worker_bindings(self):
        path = self.root / "workers/import/test_totals.py"
        path.parent.mkdir(parents=True)
        source = (
            "import unittest\n"
            "def check_sum(a, b, expected):\n"
            "    def check(self): self.assertEqual(a + b, expected)\n"
            "    return check\n"
            "class TestTotals(unittest.TestCase):\n"
        )
        bad = "    test_zero = check_sum(0, 0, 1)\n"
        good = "    test_zero = check_sum(0, 0, 0)\n"
        defined = "    def test_zero(self): self.fail()\n"
        for bindings in [
            bad + good,
            "    from operator import neg as test_zero\n" + good,
            "    for expected in (1, 0): test_zero = check_sum(0, 0, expected)\n",
            bad + "    def test_zero(self): pass\n",
            defined + good,
            defined + "TestTotals.test_zero = check_sum(0, 0, 0)\n",
            defined + "    if True: test_zero = check_sum(0, 0, 0)\n",
            bad.replace("test_zero =", "test_zero: object =") + good,
            bad + "    @unittest.skipUnless(True, 'available')\n    def test_zero(self): pass\n",
            "    @staticmethod\n    def test_zero(): assert False\n" + good,
            bad + "setattr(TestTotals, 'test_zero', check_sum(0, 0, 0))\n",
            good + "test_zero = lambda: False\ntest_zero = None\n",
        ]:
            with self.subTest(bindings=bindings):
                path.write_text(source + bindings)
                self.check("workers", "test_zero", False)

        path.write_text(source + bad + "name = 'test_zero'\nsetattr(TestTotals, name, check_sum(0, 0, 0))\n")
        self.check("workers", "literal name for setattr", False)

        # Different names must still invoke both factory results.
        path.write_text(source + bad.replace("test_zero", "test_first") + good)
        self.check("workers", "0 != 1", False)
        path.write_text(
            source + "    test_zero: object\n" + good + good.replace("test_zero", "test_first")
            + "    values = [test_zero for test_zero in range(2)]\n"
        )
        self.check("workers", "Ran 2 tests", True)

    def test_package_bindings_and_unrelated_data(self):
        package = self.root / "workers/data/checks"
        package.mkdir(parents=True)
        (package / "test_ok.py").write_text(
            "import unittest\nclass Good(unittest.TestCase):\n    def test_one(self): pass\n"
        )
        init = package / "__init__.py"
        init.write_text(
            "import unittest\nclass Good(unittest.TestCase):\n"
            "    test_zero = lambda self: self.fail()\n"
            "    test_zero = lambda self: None\n"
        )
        self.check("workers", "test_zero", False)

        (package / "test_ok.py").write_text(
            "import unittest\nclass Options: pass\n"
            "for test_option in ['size', 'count']: setattr(Options, test_option, 1)\n"
            "class Good(unittest.TestCase):\n    def test_one(self): self.assertEqual(Options.size, 1)\n"
        )
        init.write_text("")
        self.check("workers", "Ran 1 test", True)

    def test_shadowed_and_uncollected_methods(self):
        path = self.root / "workers/data/test_bindings.py"
        path.parent.mkdir(parents=True)
        for source in [
            "class Good(unittest.TestCase):\n"
            "    def test_value(self): self.fail()\n"
            "    test_value = lambda self: None\n",
            "class TestParent:\n"
            "    value = False\n"
            "    def test_value(self): assert self.value\n"
            "class Good(TestParent, unittest.TestCase): value = True\n",
            "class Good(unittest.TestCase):\n"
            "    def test_ok(self): pass\n"
            "    class Nested(unittest.TestCase):\n"
            "        def test_value(self): self.fail()\n",
        ]:
            with self.subTest(source=source):
                path.write_text("import unittest\n" + source)
                self.check("workers", "test_value", False)

    def test_async_body_must_run(self):
        path = self.root / "workers/data/test_async.py"
        path.parent.mkdir(parents=True)
        source = (
            "import unittest\nfrom contextlib import contextmanager\n"
            "@contextmanager\ndef setup_context(): yield\n"
            "class Data(unittest.IsolatedAsyncioTestCase):\n"
        )
        body = "    async def test_answer(self): self.fail('async case ran')\n"
        path.write_text(source + body)
        self.check("workers", "async case ran", False)
        path.write_text(source + "    @setup_context()\n" + body)
        self.check("workers", "test_answer", False)

    def test_unawaited_coroutines(self):
        path = self.root / "workers/data/test_async.py"
        path.parent.mkdir(parents=True)
        source = (
            "import unittest\nheld = []\nasync def answer(): assert False\n"
            "class Data(unittest.IsolatedAsyncioTestCase):\n"
        )
        for body, reason in [
            ("def test_return(self): held.append(answer()); return held[0]", "test_return"),
            ("async def test_return(self): held.append(answer()); return held[0]", "test_return"),
            ("def test_drop(self): answer()", "never awaited"),
        ]:
            with self.subTest(body=body):
                path.write_text(source + "    " + body + "\n")
                self.check("workers", reason, False)

    def test_decorated_and_async_unittest_cases(self):
        path = self.root / "workers/import/tests/test_ok.py"
        path.parent.mkdir(parents=True)
        path.write_text(
            "import unittest\n"
            "class Good(unittest.IsolatedAsyncioTestCase):\n"
            "    @unittest.skipUnless(True, 'available')\n"
            "    async def test_ok(self): self.assertTrue(True)\n"
        )
        self.check("workers", "Ran 1 test", True)

    def test_proof_audit(self):
        formal = self.root / "formal"
        formal.mkdir()
        (formal / "lakefile.toml").write_text(
            'name = "trial"\ndefaultTargets = ["Trial"]\n[[lean_lib]]\nname = "Trial"\n'
        )
        source = formal / "Trial.lean"
        source.write_text("theorem works : True := by trivial\n")
        self.check("lean", "Use the pinned toolchain", False)
        (formal / "lean-toolchain").write_text("leanprover/lean4:v4.36.0\n")
        self.check("lean", "Checked axioms", True)
        for text, reason in [
            ("theorem hole : True := by sorry", "sorryAx"),
            ("theorem hole : True := by admit", "sorryAx"),
            ("theorem valid : True := by trivial\nexample : True := by sorry", "uses `sorry`"),
            ("axiom neverUsed : False", "New axiom"),
            ("private axiom inPrivate : True", "New axiom"),
        ]:
            with self.subTest(text=text):
                source.write_text(text + "\n")
                self.check("lean", reason, False)
        valid = "theorem valid : True := by trivial\nset_option warn.sorry false in\n"
        for declaration in [
            "example : True := by sorry",
            "example : True := by admit",
            "example : True := sorryAx True false",
            "example : True := by exact (by sorry)",
            "instance : Inhabited Nat := by sorry",
            "private def incompleteDef : Nat := by sorry",
            "theorem incomplete : True := by admit",
        ]:
            with self.subTest(declaration=declaration):
                source.write_text(valid + declaration + "\n")
                self.check("lean", "sorryAx", False)
        source.write_text(
            'module\nnamespace Scope\nmacro "makeHole" : term => `(sorry)\n'
            + valid + "example : True := makeHole\nend Scope\n"
        )
        self.check("lean", "sorryAx", False)
        source.write_text(valid + "example : True := by trivial\n")
        self.check("lean", "Checked axioms", True)
        source.write_text(
            "-- sorry in a comment\n"
            "noncomputable def usesChoice : Nonempty Nat → Nat := Classical.choice\n"
        )
        self.check("lean", "Checked axioms", True)


if __name__ == "__main__":
    unittest.main()
