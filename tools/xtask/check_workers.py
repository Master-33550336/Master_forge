"""Offline worker test discovery and Lean project checks for xtask."""
import ast
from functools import wraps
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
        # Watch stderr through interpreter shutdown. A discarded coroutine may
        # warn only when its last reference goes away, after unittest said OK.
        command = [sys.executable, "-B", "-Walways::RuntimeWarning", Path(__file__).resolve(), "suite"]
        with subprocess.Popen(command, cwd=root, stderr=subprocess.PIPE) as process:
            unawaited = False
            for line in process.stderr:
                sys.stderr.buffer.write(line)
                if b"RuntimeWarning:" in line and b"never awaited" in line:
                    unawaited = True
            if process.wait():
                sys.exit(f"{root}: Worker checks failed. Check the test output.")
            if unawaited:
                sys.exit(f"{root}: A coroutine was never awaited. Await it in an async test.")


def check_declarations(path, module, covered):
    # Guard against shadowed or unreachable definitions. Only the loader
    # supplies test identities, including inherited and dynamic methods.
    class Visitor(ast.NodeVisitor):
        owner = module
        repeating = False

        def visit_ClassDef(self, node):
            outer = self.owner
            self.owner = getattr(outer, node.name, None)
            self.generic_visit(node)
            self.owner = outer

        def bind(self, owner, name, node):
            if not name.startswith("test"):
                return
            key = (owner, name)
            if self.repeating and key in covered:
                sys.exit(f"{path}:{node.lineno}: {name} can be replaced in a loop. Bind it once.")
            if key in seen:
                sys.exit(f"{path}:{node.lineno}: {name} is shadowed. Give each test a unique name.")
            seen.add(key)

        def visit_Name(self, node):
            if isinstance(node.ctx, ast.Store):
                self.bind(self.owner, node.id, node)

        def visit_alias(self, node):
            self.bind(self.owner, node.asname or node.name.split(".")[0], node)

        def visit_For(self, node):
            outer = self.repeating
            self.repeating = True
            self.generic_visit(node)
            self.repeating = outer

        visit_While = visit_For

        def visit_comprehension(self, node):
            # The iteration variable is local to the comprehension.
            self.visit(node.iter)
            for condition in node.ifs:
                self.visit(condition)

        def visit_AnnAssign(self, node):
            # A bare annotation supplies no value and does not bind the name.
            if node.value is not None:
                self.generic_visit(node)

        def target(self, expr):
            # Resolve dotted class names without evaluating user expressions.
            if isinstance(expr, ast.Name):
                return inspect.getattr_static(self.owner, expr.id, vars(module).get(expr.id))
            if isinstance(expr, ast.Attribute):
                return inspect.getattr_static(self.target(expr.value), expr.attr, None)

        def attribute(self, expr, name, node):
            owner = self.target(expr)
            if owner is module or isinstance(owner, type):
                if isinstance(name, str):
                    self.bind(owner, name, node)
                elif owner is module or any(cls is owner for cls, _ in covered):
                    sys.exit(f"{path}:{node.lineno}: Use a literal name for setattr on test classes.")

        def visit_Attribute(self, node):
            if isinstance(node.ctx, ast.Store):
                self.attribute(node.value, node.attr, node)
            self.generic_visit(node)

        def visit_Call(self, node):
            if isinstance(node.func, ast.Name) and node.func.id == "setattr" and len(node.args) == 3:
                obj, name, _ = node.args
                self.attribute(obj, name.value if isinstance(name, ast.Constant) else None, node)
            self.generic_visit(node)

        def visit_FunctionDef(self, node):
            # The decorated result binds once. Local names belong to the body.
            self.bind(self.owner, node.name, node)
            if node.name.startswith("test") and (self.owner, node.name) not in covered:
                sys.exit(f"{path}:{node.lineno}: {node.name} did not run. Use a unittest.TestCase method.")

        visit_AsyncFunctionDef = visit_FunctionDef

    seen = set()
    Visitor().visit(ast.parse(path.read_bytes(), filename=str(path)))


def track_method(test, path, pending):
    name = test._testMethodName
    method = getattr(test, name)
    key = unittest.TestCase.id(test)
    if key in pending:
        sys.exit(f"{path}: {key} collected twice. Use distinct test names.")
    pending.add(key)

    def check(value):
        if inspect.isawaitable(value) or inspect.isgenerator(value) or inspect.isasyncgen(value):
            if inspect.iscoroutine(value):
                value.close()
            pending.add(key)
            raise AssertionError(
                f"{path}: {key} returned an awaitable or generator. Run the body in the test."
            )
        return value

    # Preserve unittest's async dispatch and skip/expected-failure decorators.
    if inspect.iscoroutinefunction(method) and isinstance(test, unittest.IsolatedAsyncioTestCase):
        @wraps(method)
        async def run():
            pending.remove(key)
            return check(await method())
    else:
        @wraps(method)
        def run():
            pending.remove(key)
            return check(method())

    setattr(test, name, run)


def suite():
    # Discovery only descends into packages. Start again at each directory
    # separated from its parent by a missing __init__.py.
    files = test_files(Path.cwd())
    roots = {Path.cwd()}
    for path in files:
        root = path.parent
        while root != Path.cwd() and (root / "__init__.py").is_file():
            root = root.parent
        roots.add(root)

    pending = set()

    class Loader(unittest.TestLoader):
        def loadTestsFromModule(self, module, *, pattern=None):
            path = Path(module.__file__).absolute()
            if getattr(module, "load_tests", None) is not None:
                sys.exit(f"{path}: Remove load_tests so every unittest case is collected.")
            tests = super().loadTestsFromModule(module, pattern=pattern)
            covered = set()
            for cases in tests:
                for test in cases:
                    track_method(test, path, pending)
                    # An inherited method covers the mixin that supplied it.
                    for cls in type(test).__mro__:
                        covered.add((cls, test._testMethodName))
                        if test._testMethodName in vars(cls):
                            break

            for name, obj in vars(module).items():
                if not isinstance(obj, type):
                    if name.startswith("test") and callable(obj):
                        sys.exit(f"{path}: {name} did not run. Use a unittest.TestCase method.")
                    continue
                if obj.__module__ != module.__name__ and not name.startswith("Test"):
                    continue
                standalone = name.startswith("Test") and not issubclass(obj, unittest.TestCase)
                for method in self.getTestCaseNames(obj):
                    if standalone or (obj, method) not in covered:
                        sys.exit(f"{path}: {name}.{method} did not run. Use a unittest.TestCase method.")
            if path in files or covered:
                check_declarations(path, module, covered)
            if covered:
                files.discard(path)
            return tests

    tests = unittest.TestSuite(Loader().discover(str(root)) for root in sorted(roots))
    result = unittest.TextTestRunner().run(tests)
    if not result.wasSuccessful() or result.skipped:
        sys.exit("Worker test failed or skipped. Check the test output.")
    if pending:
        sys.exit(f"{min(pending)} did not run. Use the standard unittest runner.")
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
