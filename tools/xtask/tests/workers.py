"""Run through Python unittest with the pinned Lean installation, offline."""
from pathlib import Path
import re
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

    def check(self, area, expected, success, *flags):
        result = subprocess.run(
            [sys.executable, "-B", SCRIPT, area, *flags], cwd=self.root, text=True,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.assertEqual(result.returncode == 0, success, result.stdout)
        self.assertIn(expected, result.stdout)
        return result.stdout

    def unsupported(self, path, reason=""):
        output = self.check("workers", "unsupported test form:", False)
        self.assertRegex(output, rf"unsupported test form: {re.escape(str(path))}:[1-9]\d* .+")
        self.assertIn(reason, output)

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

    def test_worker_venv_modes(self):
        path = self.root / "workers/import/test_mixed.py"
        path.parent.mkdir(parents=True)
        source = """import unittest
def needs_worker_venv(test):
    return test

def test_plain():
    print("plain ran")

@needs_worker_venv
def test_package():
    print("package ran")

class Cases(unittest.TestCase):
    @needs_worker_venv
    def test_model(self):
        print("model ran")
"""
        path.write_text(source)
        full = self.check("workers", "Ran 3 tests", True)
        self.assertIn("package ran", full)
        self.assertIn("model ran", full)
        self.assertNotIn("not run here", full)
        flag = "--unmarked-only"
        for body, error in [("self.skipTest('control')", "failed or skipped"),
                            ("import absent_worker_package", "ModuleNotFoundError")]:
            path.write_text(source.replace('print("model ran")', body))
            self.check("workers", error, False)
            subset = self.check("workers", "Ran 1 test", True, flag)
            self.assertIn("plain ran", subset)
            self.assertNotIn("package ran", subset)
            self.assertIn("not run here: local gate: test_mixed.test_package", subset)
            self.assertIn("not run here: local gate: test_mixed.Cases.test_model", subset)
            self.assertIn("not run here: local gate: 2 tests", subset)
        path.write_text(source.replace('print("plain ran")', 'raise AssertionError("ordinary")'))
        self.check("workers", "AssertionError: ordinary", False, flag)

    def test_only_marked_tests_still_reported(self):
        path = self.root / "workers/data/test_local.py"
        path.parent.mkdir(parents=True)
        path.write_text("def needs_worker_venv(test): return test\n"
                        "@needs_worker_venv\ndef test_only(): raise AssertionError('local')\n")
        self.check("workers", "AssertionError: local", False)
        out = self.check("workers", "not run here: local gate: test_local.test_only",
                         True, "--unmarked-only")
        self.assertIn("not run here: local gate: 1 test", out)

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
        for extra in [
            "def load_tests(loader, tests, pattern):\n    return loader.loadTestsFromTestCase(First)\n",
            "    def run(self, result): return result\n", "",
        ]:
            with self.subTest(extra=extra):
                path.write_text(cases + extra)
                self.unsupported(path)
        path.write_text(cases.replace("value = 2", "value = 1"))
        self.unsupported(path)

    def test_uncollected_runtime_class_methods(self):
        path = self.root / "workers/import/test_numbers.py"
        path.parent.mkdir(parents=True)
        path.with_name("support.py").write_text(
            "class SharedChecks:\n    def test_answer(self): assert False\n"
            "class TestNumbers:\n    def test_answer(self): assert False\n"
        )
        passing = "import unittest\nclass Basic(unittest.TestCase):\n    def test_ok(self): pass\n"
        for source in [
            "from support import SharedChecks\nclass TestNumbers(SharedChecks): pass\n",
            "from support import TestNumbers\n",
            "def register(cls):\n"
            "    def verify(self): assert False\n"
            "    cls.test_answer = verify\n"
            "    return cls\n"
            "@register\nclass TestNumbers: pass\n",
        ]:
            with self.subTest(source=source):
                path.write_text(passing + source)
                self.unsupported(path, "TestNumbers.test_answer")

    def test_comprehension_targets_are_local(self):
        path = self.root / "workers/data/test_numbers.py"
        path.parent.mkdir(parents=True)
        for expression in [
            "[test_value for test_value in range(3)]",
            "{test_value for test_value in range(3)}",
            "{test_value: 0 for test_value in range(3)}",
            "tuple(test_value for test_value in range(3))",
        ]:
            for owner in ("module", "class"):
                with self.subTest(expression=expression, owner=owner):
                    assignment = f"values = {expression}\n"
                    case = "class Numbers(unittest.TestCase):\n"
                    if owner == "module":
                        source = assignment + case
                        values = "values"
                    else:
                        source = case + "    " + assignment
                        values = "self.values"
                    path.write_text(
                        "import unittest\n" + source +
                        "    def test_items(self):\n"
                        f"        self.assertEqual(set({values}), {{0, 1, 2}})\n"
                        "        self.assertNotIn('test_value', globals())\n"
                        "        self.assertFalse(hasattr(self, 'test_value'))\n"
                    )
                    self.check("workers", "Ran 1 test", True)

    def test_comprehension_outer_bindings_are_refused(self):
        path = self.root / "workers/data/test_numbers.py"
        path.parent.mkdir(parents=True)
        for source in [
            "test_outer = [test_value for test_value in range(3)]",
            "values = [(test_outer := v) for v in range(3)]",
            "values = [v for v in range(3) if (test_outer := v)]",
            "class Numbers: pass\nvalues = [0 for Numbers.test_outer in range(3)]",
        ]:
            with self.subTest(source=source):
                path.write_text(source + "\ndef test_ok(): pass\n")
                self.unsupported(path, "test_outer")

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
                self.unsupported(path)

        path.write_text(source + bad + "name = 'test_zero'\nsetattr(TestTotals, name, check_sum(0, 0, 0))\n")
        self.unsupported(path)
        path.write_text(source + bad.replace("test_zero", "test_first") + good)
        self.unsupported(path)
        path.write_text(
            source + "    test_zero: object\n" + good + good.replace("test_zero", "test_first")
            + "    values = [test_zero for test_zero in range(2)]\n"
        )
        self.unsupported(path)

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
        self.unsupported(package / "test_ok.py")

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
                self.unsupported(path)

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

    def test_plain_functions_and_runtime_coverage(self):
        path = self.root / "workers/import/other_test.py"
        path.parent.mkdir(parents=True)
        source = (
            "import unittest\nclass Basic(unittest.TestCase):\n"
            "    def test_ok(self): pass\n"
            "def test_answer(): assert False, 'module function ran'\n"
        )
        path.write_text(source)
        self.check("workers", "module function ran", False)
        path.write_text(source.replace("assert False", "assert True"))
        self.check("workers", "Ran 2 tests", True)
        path.write_text(source.replace("class Basic(unittest.TestCase):",
                                       "class Basic(unittest.TestCase):\n    def run(self, result): return result")
                        .replace("assert False", "assert True"))
        self.check("workers", "Basic.test_ok did not run", False)

    def test_unsupported_worker_forms(self):
        path = self.root / "workers/import/test_numbers.py"
        path.parent.mkdir(parents=True)
        (path.parent / "factory.py").write_text(
            "def fails(self): self.fail()\ndef passes(self): pass\n"
        )
        common = (
            "import unittest\n"
            "def case(value):\n"
            "    def test(self): self.assertTrue(value)\n"
            "    return test\n"
            "class Basic(unittest.TestCase):\n"
            "    def test_ok(self): pass\n"
        )
        start = "class Totals(unittest.TestCase):\n"
        nested = "class TestOuter:\n    class TestInner(unittest.TestCase):\n"
        for source in [
            nested + "        test_row = case(False)\n",
            nested + "        from factory import fails as test_row\n",
            nested + "        def test_row(self): self.fail()\n",
            nested + "        test_row = case(False)\n        test_other = case(True)\n",
            nested + "        test_row = case(False)\n        test_row = case(True)\nTotals = TestOuter.TestInner\n",
            "class Outer:\n    if True:\n        class Nested(unittest.TestCase):\n            test_row = case(False)\n",
            start + "    test_row = case(False)\n",
            start + "    test_a = case(True)\n    test_b = case(True)\n",
            start + "    test_sum: object\n",
            start + "    test_sum: object = case(False)\n    test_sum: object = case(True)\n",
            start + "    test_a = case(False)\n    from factory import passes as test_a\n",
            start + "    from factory import fails as test_a\n    test_a = case(True)\n",
            start + "    from factory import fails as test_a\n    from factory import passes as test_a\n",
            start + "    for row in (False, True):\n        test_row = case(row)\n",
            start + "    for row in (False, True):\n        def test_row(self, v=row): self.assertTrue(v)\n",
            start + "    test_a = case(False)\n    if True: test_a = case(True)\n",
            start + "    if True:\n        def test_a(self): self.fail()\n    def test_a(self): pass\n",
            start + "    if True: test_a = case(True)\n    else: test_a = case(True)\n",
            "for value in (False, True): Basic.test_result = case(value)\n",
            "from builtins import setattr as attach\nfor v in (False, True): attach(Basic, 'test_a', case(v))\n",
            "attach = setattr\nattach(Basic, 'test_ok', case(True))\n",
            "globals()['test_x'] = lambda: None\n",
            "vars()['test_x'] = lambda: None\n",
            "def load_tests(loader, suite, pattern): return suite\n",
            "if True:\n    def test_conditional(): pass\n",
            "try:\n    def test_conditional(): pass\nfinally: pass\n",
            "while False:\n    def test_conditional(): pass\n",
            "def testFixture(): assert False\n",
            "def test_fixture(tmp_path): pass\n",
            "import pytest\n@pytest.mark.parametrize('n', [1])\ndef test_p(n): pass\n",
            "from pytest import mark\n@mark.slow\ndef test_marked(): pass\n",
            "import pytest as p\n",
            "pytestmark = []\n",
            "def test_same(): assert False\ndef test_same(): pass\n",
            "from unittest.mock import patch\n" + start + "    @patch('sys.exit')\n    def test_patch(self, mock): pass\n",
            "from functools import wraps\ndef wrap(fn):\n    @wraps(fn)\n    def ignore(self): pass\n    return ignore\n"
            + start + "    @wrap\n    def test_item(self): self.fail()\n",
        ]:
            with self.subTest(source=source):
                path.write_text(common + source)
                self.unsupported(path)

        for rows in ["[('zero', False), ('zero', True)]", "[('one', False), ('zero', True)]",
                     "[('one', True), ('zero', True)]"]:
            for source in [
                start + f"    for name, value in {rows}:\n        locals()['test_'+name] = case(value)\n",
                f"for name, value in {rows}: setattr(Basic, 'test_'+name, case(value))\n",
            ]:
                with self.subTest(source=source):
                    path.write_text(common + source)
                    self.unsupported(path)

    def test_platform_branches_and_local_loops(self):
        path = self.root / "workers/data/test_options.py"
        path.parent.mkdir(parents=True)
        header = "import sys, unittest\nclass Platform(unittest.TestCase):\n"
        for other in ["else:", "if sys.platform == 'darwin':"]:
            path.write_text(header + "    if sys.platform == 'darwin':\n"
                            "        def test_path(self): self.assertEqual(sys.platform, 'darwin')\n"
                            f"    {other}\n        def test_path(self): self.assertNotEqual(sys.platform, 'darwin')\n")
            self.unsupported(path, "test_path")
        loop = ("class Options: pass\n"
                "for test_option in ['size', 'count']: setattr(Options, test_option, 1)\n"
                "for test_option in ['other']: setattr(Options, test_option, 2)\n")
        path.write_text(loop + header + "    def test_path(self): self.assertEqual(Options.size + Options.other, 3)\n")
        self.unsupported(path)
        path.write_text(header + "    def test_path(self):\n"
                        + "".join("        " + line for line in loop.splitlines(True))
                        + "        self.assertEqual(Options.size + Options.other, 3)\n")
        self.check("workers", "Ran 1 test", True)

    def test_direct_method_signature_and_read_only_setup(self):
        path = self.root / "workers/data/test_methods.py"
        path.parent.mkdir(parents=True)
        header = "import unittest\nclass Cases(unittest.TestCase):\n"
        with self.subTest("fixture"):
            path.write_text(header + "    def test_value(self, tmp_path): pass\n")
            self.unsupported(path, "test_value")
        with self.subTest("read-only"):
            path.write_text(
                "origin = globals().get('__name__')\n" + header
                + "    name = locals().get('__module__')\n"
                "    async def test_value(self): self.assertEqual(self.name, origin)\n"
                "attributes = sorted(vars(Cases))\n"
            )
            self.check("workers", "Ran 1 test", True)

    def test_replacements_before_discovery(self):
        path = self.root / "workers/data/test_lost.py"
        path.parent.mkdir(parents=True)
        for source in [
            "scope = globals()\nscope['test_lost'] = lambda: False\ndef test_lost(): pass\n",
            "import unittest\nclass Lost(unittest.TestCase):\n"
            "    def __init__(self, name):\n"
            "        super().__init__(name)\n"
            "        self.test_lost = lambda: None\n"
            "    def test_lost(self): self.fail()\n",
        ]:
            with self.subTest(source=source):
                path.write_text(source)
                self.unsupported(path)

    def test_subtests_skip_and_generator_return(self):
        path = self.root / "workers/data/test_cases.py"
        path.parent.mkdir(parents=True)
        header = "import unittest\nclass Basic(unittest.TestCase):\n"
        path.write_text(header + "    @unittest.skip('unavailable')\n    def test_value(self): pass\n")
        self.check("workers", "not checked", False)
        path.write_text(header + "    def test_value(self): return (1/i for i in [0])\n")
        self.check("workers", "generator", False)
        loop = "    def test_value(self):\n        for i in range(3):\n            with self.subTest(i=i): self.assertLess(i, 2)\n"
        path.write_text(header + loop)
        self.check("workers", "2 not less than 2", False)
        path.write_text(header + loop.replace("range(3)", "range(2)"))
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
