"""Offline worker test discovery and Lean project checks for xtask."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

LEAN = "611c117bfaf7b7ae1cfcf246ce6fba31e8f509e9"
RELEASE = "leanprover/lean4:v4.36.0"


def workers():
    for name in ("import", "data"):
        root = Path("workers") / name
        if not root.is_dir() or not any(root.rglob("test*.py")):
            print(f"{root} not checked: no tests yet", flush=True)
            continue
        # Isolate each root. Modules in both workers can have the same name.
        subprocess.run([sys.executable, "-B", Path(__file__).resolve(), "suite"],
                       cwd=root, check=True)


def suite():
    # Discovery only descends into packages. Start again at each directory
    # separated from its parent by a missing __init__.py.
    files = {path for path in Path.cwd().rglob("test*.py") if path.is_file()}
    roots = {Path.cwd()}
    for path in files:
        root = path.parent
        while root != Path.cwd() and (root / "__init__.py").is_file():
            root = root.parent
        roots.add(root)

    class Loader(unittest.TestLoader):
        def loadTestsFromModule(self, module, *args, **kwargs):
            if filename := getattr(module, "__file__", None):
                files.discard(Path(filename).absolute())
            return super().loadTestsFromModule(module, *args, **kwargs)

    tests = unittest.TestSuite(Loader().discover(str(root)) for root in sorted(roots))
    if files:
        sys.exit(f"Test file not discovered: {min(files)}. Check its name and package.")
    if not tests.countTestCases():
        sys.exit("Test files found but no tests discovered. Check the test packages.")
    result = unittest.TextTestRunner().run(tests)
    if not result.wasSuccessful() or result.skipped:
        sys.exit("Worker test failed or skipped. Check the test output.")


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
    # Anonymous examples do not survive in the exported environment.
    # Reject their proof-hole warnings before auditing exported declarations.
    build = subprocess.run([*lake, "--no-ansi", "build"], cwd=root, env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    print(build.stdout, end="", flush=True)
    build.check_returncode()
    if any(line.startswith("warning: ") and ": declaration uses `sorry`" in line
           for line in build.stdout.splitlines()):
        sys.exit("Proof hole (sorryAx). Replace sorry or admit with a proof.")
    lib = root / ".lake/build/lib/lean"
    modules = []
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
        modules.append(".".join(parts))
    if not modules or len(set(modules)) != len(modules):
        sys.exit("Expected distinct built proof modules in formal/.")
    # A non-module root imports private declarations too.
    imports = "".join(f"import {m}\n" for m in modules)
    names = ", ".join("`" + m for m in modules)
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
