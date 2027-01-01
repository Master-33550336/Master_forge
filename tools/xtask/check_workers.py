"""Offline worker test discovery and Lean project checks for xtask."""
import ast
import inspect
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

LEAN = "611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9"
RELEASE = "leanprover/lean4:v4.36.0"


def test_files(root):
    return {path for pattern in ("test*.py", "*_test.py")
            for path in root.rglob(pattern) if path.is_file()}


def workers():
    for name in ("import", "data"):
        root = Path("workers") / name
        if not root.is_dir() or not test_files(root):
            print(f"{root} not checked: no tests yet", flush=True)
            continue
        # Isolate each root. Modules in both workers can have the same name.
        subprocess.run([sys.executable, "-B", Path(__file__).resolve(), "suite"],
                       cwd=root, check=True)


def test_definitions(path):
    # Include module functions and class methods, but not local helpers.
    definitions = {}

    class Visitor(ast.NodeVisitor):
        def visit_FunctionDef(self, node):
            if node.name.startswith("test"):
                first = (node.decorator_list or [node])[0]
                definitions[first.lineno] = node.name

        visit_AsyncFunctionDef = visit_FunctionDef

    Visitor().visit(ast.parse(path.read_bytes(), filename=str(path)))
    return definitions


def suite():
    # Discovery only descends into packages. Start again at each directory
    # separated from its parent by a missing __init__.py.
    files = test_files(Path.cwd())
    missing = {path: test_definitions(path) for path in files}
    roots = {Path.cwd()}
    for path in files:
        root = path.parent
        while root != Path.cwd() and (root / "__init__.py").is_file():
            root = root.parent
        roots.add(root)

    class Result(unittest.TextTestResult):
        def startTest(self, test):
            super().startTest(test)
            # Importing a file does not mean unittest ran each test in it.
            method = inspect.unwrap(getattr(test, test._testMethodName, None))
            code = getattr(method, "__code__", None)
            if not code or inspect.isgeneratorfunction(method) or inspect.isasyncgenfunction(method):
                return
            if inspect.iscoroutinefunction(method) and not isinstance(test, unittest.IsolatedAsyncioTestCase):
                return
            path = Path(code.co_filename).absolute()
            files.discard(path)
            if path in missing:
                missing[path].pop(code.co_firstlineno, None)

    tests = unittest.TestSuite(unittest.TestLoader().discover(str(root)) for root in sorted(roots))
    result = unittest.TextTestRunner(resultclass=Result).run(tests)
    if not result.wasSuccessful() or result.skipped:
        sys.exit("Worker test failed or skipped. Check the test output.")
    for path, definitions in sorted(missing.items()):
        for line, name in definitions.items():
            sys.exit(f"{path}:{line}: {name} did not run. Use a unittest.TestCase method.")
    if files:
        sys.exit(f"Test file not discovered: {min(files)}. Supply a runnable unittest.TestCase.")
    if not result.testsRun:
        sys.exit("Test files found but no tests ran. Check the test packages.")


AUDIT = """
open Lean Elab Command
run_cmd do
  let env ← getEnv
  let mut count : Nat := 0
  for (name, info) in env.constants.toList do
    let some index := env.getModuleIdxFor? name | continue
    let origin := env.header.moduleNames[index.toNat]!
    if !projectModules.contains origin then continue
    count := count + 1
    if let .axiomInfo _ := info then
      throwError "New axiom {name} in {origin}"
    for ax in ← collectAxioms name do
      unless #[`propext, `Classical.choice, `Quot.sound].contains ax do
        throwError "Forbidden axiom {ax} in {name}"
  if count == 0 then throwError "No project declarations checked"
  logInfo m!"Checked axioms of {count} declarations"
"""


def lean():
    root = Path("formal")
    if not any((root / f"lakefile.{ext}").is_file() for ext in ("lean", "toml")):
        print("formal not checked: no Lake project yet")
        return
    pin = root / "lean-toolchain"
    if not pin.is_file() or pin.read_text().strip() != RELEASE:
        sys.exit(f"Use the pinned toolchain {RELEASE} in formal/lean-toolchain.")
    # Use installed binaries directly. Do not ask a version manager to fetch.
    installed = Path.home() / ".elan/toolchains" / RELEASE.replace("/", "--").replace(":", "---") / "bin"
    bin_dir = installed if installed.is_dir() else None
    if bin_dir is None:
        path = shutil.which("lean")
        if not path or Path(path).parent.name == "bin" and Path(path).parent.parent.name == ".elan":
            sys.exit("The pinned Lean installation is required for this project.")
        bin_dir = Path(path).parent
    if subprocess.check_output([bin_dir / "lean", "--githash"], text=True).strip() != LEAN:
        sys.exit("Wrong Lean build. Check the pinned commit.")
    env = dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ.get("PATH", ""))
    lake = [bin_dir / "lake"]
    subprocess.run([*lake, "build"], cwd=root, env=env, check=True)
    lib = root / ".lake/build/lib/lean"
    sources = {}
    for source in sorted(root.rglob("*.lean")):
        rel = source.relative_to(root)
        if ".lake" in rel.parts or rel == Path("lakefile.lean"):
            continue
        candidates = [rel.with_suffix(".olean").parts[i:] for i in range(len(rel.parts))]
        matches = [lib.joinpath(*parts) for parts in candidates if lib.joinpath(*parts).is_file()]
        if len(matches) != 1:
            sys.exit(f"Expected one built module for {source}. Check the Lake targets.")
        parts = matches[0].relative_to(lib).with_suffix("").parts
        if not all(part.isidentifier() for part in parts):
            sys.exit(f"Cannot identify the module for {source}.")
        module = ".".join(parts)
        if module in sources:
            sys.exit(f"Multiple sources for {module}. Check the Lake targets.")
        sources[module] = rel
    if not sources:
        sys.exit("Expected built proof modules in formal/.")
    frontend = Path(__file__).resolve().with_name("CheckProofs.lean")
    for module, source in sources.items():
        subprocess.run([*lake, "env", "lean", "--run", frontend, source, module],
                       cwd=root, env=env, check=True)
    # A non-module root imports private declarations too.
    imports = "".join(f"import {m}\n" for m in sources)
    names = ", ".join("`" + m for m in sources)
    audit = AUDIT.replace("projectModules", f"#[{names}]")
    with tempfile.TemporaryDirectory() as tmp:
        check = Path(tmp) / "Audit.lean"
        check.write_text("import Lean\n" + imports + audit, encoding="utf-8")
        subprocess.run([*lake, "env", "lean", check], cwd=root, env=env, check=True)


if __name__ == "__main__":
    try:
        {"workers": workers, "suite": suite, "lean": lean}[sys.argv[1]]()
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
