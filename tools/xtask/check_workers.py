"""Offline worker test discovery and Lean project checks for xtask."""
import ast
import asyncio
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


def workers(unmarked_only=False):
    for name in ("import", "data"):
        root = Path("workers") / name
        if not root.is_dir() or not test_files(root):
            print(f"{root} not checked: no tests yet", flush=True)
            continue
        # Isolate each root. Modules in both workers can have the same name.
        # Watch stderr through interpreter shutdown. A discarded coroutine may
        # warn only when its last reference goes away, after unittest said OK.
        command = [sys.executable, "-B", "-Walways::RuntimeWarning", Path(__file__).resolve(), "suite"]
        if unmarked_only:
            command.append("--unmarked-only")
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


def unsupported(path, line, reason):
    sys.exit(f"unsupported test form: {path}:{line} {reason}")


def declarations(path):
    """List only direct test definitions, before importing the worker module."""
    tree = ast.parse(path.read_bytes(), filename=str(path))
    direct = {node: None for node in tree.body}
    for cls in tree.body:
        if isinstance(cls, ast.ClassDef):
            direct.update((member, cls.name) for member in cls.body)
    tests = {}
    namespace = {"setattr", "locals", "globals", "vars"}

    def refuse(node, reason):
        unsupported(path, node.lineno, reason)

    def binding(node, name):
        if name.startswith("test_") or name in {"load_tests", "pytestmark"}:
            refuse(node, f"{name} must not be bound here. Use a direct test definition.")

    # Only a direct read may use a namespace mapping. A saved reference
    # could replace declarations before the loader ever sees them.
    reads = set()
    local_targets = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.comprehension):
            # Only iteration names are local. Attribute writes and assignment
            # expressions in the body or conditions still bind outside.
            local_targets.update(target for target in ast.walk(node.target)
                                 if isinstance(target, ast.Name) and isinstance(target.ctx, ast.Store))
        if isinstance(node, ast.Attribute) and node.attr in {"get", "keys", "values", "items"}:
            reads.add(node.value)
        if isinstance(node, ast.Subscript) and isinstance(node.ctx, ast.Load):
            reads.add(node.value)
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
            if node.func.id in {"sorted", "len", "list", "tuple", "dict", "set"}:
                reads.update(node.args)
        # Detect pytest before importing the file, even if it isn't installed.
        if isinstance(node, (ast.Import, ast.ImportFrom)):
            names = [node.module] if isinstance(node, ast.ImportFrom) else [a.name for a in node.names]
            if any(name and name.split(".")[0] == "pytest" for name in names):
                refuse(node, "pytest imports and markers are not supported.")

    class Visitor(ast.NodeVisitor):
        def visit_FunctionDef(self, node):
            # Function bodies have their own scope. Only the definition binds here.
            name = node.name
            if name == "load_tests":
                refuse(node, "Remove custom load_tests.")
            if not name.startswith("test"):
                return
            if not name.startswith("test_"):
                refuse(node, f"Rename {name} to start with test_.")
            if node not in direct:
                refuse(node, f"Define {name} directly in the module or top-level TestCase.")
            owner = direct[node]
            if (owner, name) in tests:
                refuse(node, f"Duplicate {name}. Give each test a unique name.")
            if owner is None and isinstance(node, ast.AsyncFunctionDef):
                refuse(node, f"Put async {name} on an IsolatedAsyncioTestCase.")
            args = node.args
            positional = len(args.posonlyargs) + len(args.args)
            if positional != int(owner is not None) or args.kwonlyargs or args.vararg or args.kwarg:
                refuse(node, f"{name} takes only self on a TestCase and no arguments at module level. "
                             "pytest fixtures are unsupported.")
            tests[owner, name] = node

        visit_AsyncFunctionDef = visit_FunctionDef

        def visit_ClassDef(self, node):
            binding(node, node.name)
            if node not in tree.body and any(
                getattr(base, "id", getattr(base, "attr", "")).endswith("TestCase")
                for base in node.bases
            ):
                refuse(node, f"Move nested TestCase {node.name} to module scope.")
            self.generic_visit(node)

        def visit_alias(self, node):
            binding(node, node.asname or node.name.split(".")[0])
            if node.name in namespace or node.name == "*":
                refuse(node, f"Remove dynamic namespace import {node.name}.")

        def visit_Call(self, node):
            if (node in reads and isinstance(node.func, ast.Name)
                    and node.func.id in {"locals", "globals", "vars"}):
                for arg in [*node.args, *node.keywords]:
                    self.visit(arg)
                return
            self.generic_visit(node)

        def visit_Name(self, node):
            if isinstance(node.ctx, ast.Load):
                if node.id in namespace:
                    refuse(node, f"Move {node.id} into a function. Define tests directly.")
            elif node not in local_targets:
                binding(node, node.id)

        def visit_Attribute(self, node):
            if isinstance(node.ctx, ast.Load):
                if node.attr in namespace:
                    refuse(node, f"Move {node.attr} into a function. Define tests directly.")
            else:
                binding(node, node.attr)
            self.generic_visit(node)

    Visitor().visit(tree)
    return tests


def verify_definition(path, node, function, name):
    # Compare the actual function, not __wrapped__. A wrapper can omit the body.
    if getattr(function, "__unittest_skip__", False):
        unsupported(path, node.lineno, f"{name} not checked: {function.__unittest_skip_why__}")
    if getattr(function, "pytestmark", None) is not None:
        unsupported(path, node.lineno, f"Remove pytest markers from {name}.")
    first = (node.decorator_list or [node])[0].lineno
    if (not inspect.isfunction(function) or function.__qualname__ != name
            or Path(function.__code__.co_filename).absolute() != path
            or function.__code__.co_firstlineno != first):
        unsupported(path, node.lineno, f"{name} was replaced. Keep the original definition.")


def tracked(method, key, path, pending, isolated=False):
    if key in pending:
        unsupported(path, 1, f"{key} collected twice. Use distinct test names.")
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

    if inspect.iscoroutinefunction(method) and isolated:
        @wraps(method)
        async def run():
            pending.remove(key)
            return check(await method())
    else:
        @wraps(method)
        def run():
            pending.remove(key)
            if inspect.iscoroutinefunction(method):
                return check(asyncio.run(method()))
            return check(method())

    return run


def suite(unmarked_only=False):
    files = test_files(Path.cwd())
    roots = {Path.cwd()}
    sources = set(files)
    for path in files:
        root = path.parent
        while root != Path.cwd() and (root / "__init__.py").is_file():
            sources.add(root / "__init__.py")
            root = root.parent
        roots.add(root)

    expected = {path: declarations(path) for path in sorted(sources)}
    pending = set()
    omitted = []

    def local_only(node, label):
        if unmarked_only and any(isinstance(d, ast.Name) and d.id == "needs_worker_venv"
                                 for d in node.decorator_list):
            omitted.append(label)
            return True
        return False

    class Loader(unittest.TestLoader):
        def _match_path(self, path, full_path, pattern):
            return Path(full_path) in files

        def loadTestsFromModule(self, module, *, pattern=None):
            path = Path(module.__file__).absolute()
            declared = expected[path] if path in expected else declarations(path)
            if hasattr(module, "load_tests"):
                unsupported(path, 1, "Remove custom load_tests.")

            tests = super().loadTestsFromModule(module, pattern=pattern)
            selected = unittest.TestSuite()
            collected = {}
            for cases in tests:
                for case in cases:
                    cls = type(case)
                    name = case._testMethodName
                    key = (cls.__qualname__, name)
                    label = ".".join(key)
                    if key not in declared:
                        unsupported(path, 1, f"Define {label} directly in a top-level TestCase.")
                    function = vars(cls).get(name)
                    verify_definition(path, declared[key], function, label)
                    method = getattr(case, name)
                    if (not inspect.ismethod(method) or method.__func__ is not function
                            or method.__self__ is not case):
                        unsupported(path, declared[key].lineno, f"{label} was replaced on the test instance.")
                    collected[key] = cls
                    identity = unittest.TestCase.id(case)
                    if local_only(declared[key], identity):
                        continue
                    run = tracked(method, identity, path, pending,
                                  isinstance(case, unittest.IsolatedAsyncioTestCase))
                    setattr(case, name, run)
                    selected.addTest(case)

            for name, obj in vars(module).items():
                if name.startswith("test") and callable(obj) and (None, name) not in declared:
                    unsupported(path, 1, f"Define {name} directly in the module.")
                if isinstance(obj, type) and (obj.__module__ == module.__name__ or name.startswith("Test")):
                    # Imports, inheritance and decorators can add methods absent from the source.
                    for method in self.getTestCaseNames(obj):
                        if collected.get((obj.__qualname__, method)) is not obj:
                            unsupported(path, 1, f"{name}.{method} was not collected. "
                                                 "Define it directly in a top-level TestCase.")
            for (owner, name), node in declared.items():
                if owner is None:
                    function = vars(module).get(name)
                    verify_definition(path, node, function, name)
                    identity = f"{module.__name__}.{name}"
                    if local_only(node, identity):
                        continue
                    method = tracked(function, identity, path, pending)
                    selected.addTest(unittest.FunctionTestCase(method))
                elif (owner, name) not in collected:
                    unsupported(path, node.lineno, f"{owner}.{name} was not collected. Use unittest.TestCase.")
            if declared:
                files.discard(path)
            return selected

    tests = unittest.TestSuite(Loader().discover(str(root)) for root in sorted(roots))
    if unmarked_only:
        prefix = f"workers/{Path.cwd().name} not run here: local gate:"
        for name in sorted(omitted):
            print(prefix, name)
        print(prefix, len(omitted), "test" if len(omitted) == 1 else "tests", flush=True)
    result = unittest.TextTestRunner().run(tests)
    if not result.wasSuccessful() or result.skipped:
        sys.exit("Worker test failed or skipped. Skipped tests are not checked. Check the test output.")
    if pending:
        sys.exit(f"{min(pending)} did not run. Use the standard unittest runner.")
    if files:
        sys.exit(f"Test file not discovered: {min(files)}. Supply a runnable test.")
    if not result.testsRun and not omitted:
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
        if sys.argv[1:] == ["lean"]:
            lean()
        elif sys.argv[1:2] in (["workers"], ["suite"]) and sys.argv[2:] in ([], ["--unmarked-only"]):
            {"workers": workers, "suite": suite}[sys.argv[1]](bool(sys.argv[2:]))
        else:
            sys.exit("Use workers [--unmarked-only] or lean.")
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
