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
            ("axiom neverUsed : False", "New axiom"),
            ("private axiom inPrivate : True", "New axiom"),
        ]:
            with self.subTest(text=text):
                source.write_text(text + "\n")
                self.check("lean", reason, False)
        source.write_text(
            "-- sorry in a comment\n"
            "noncomputable def usesChoice : Nonempty Nat → Nat := Classical.choice\n"
        )
        self.check("lean", "Checked axioms", True)


if __name__ == "__main__":
    unittest.main()
