"""Private adapter for one pinned and staged ONNX extraction."""
import json
import mmap
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from importer import VersionMismatch, environment
from onnx_data import import_onnx


def tool_bytes(tools):
    return json.dumps(tools, sort_keys=True, separators=(",", ":")).encode("ascii")


def run(args, control, reply):
    try:
        tools = environment()
        pinned = True
    except VersionMismatch as exc:
        tools = exc.tools
        pinned = False
    reply.write(tool_bytes(tools) + b"\n")
    reply.flush()
    if control.readline() != b"go\n" or not pinned:
        return "Denied"
    source, size, depth, *external = args
    raw = Path(source).read_bytes()
    limits = dict(budget=int(size), depth=int(depth))
    if external:
        name, staged = external
        with open(staged, "rb") as file:
            if Path(staged).stat().st_size:
                with mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as view:
                    result = import_onnx(raw, blobs={name: view}, **limits)
            else:
                result = import_onnx(raw, blobs={name: b""}, **limits)
    else:
        result = import_onnx(raw, blobs={}, **limits)
    if result.tools != tools:
        return "Denied"
    if result.kind == "Captured":
        record = result.record
        Path("graph").write_bytes(record["graph"].data)
        evidence = dict(source=source, external=external, coverage=record["coverage"],
                        holes=record["holes"], reasons=record["reasons"])
        name = "unresolved" if record["coverage"]["unknown_schemas"] else "evidence"
        Path(name).write_bytes(json.dumps(evidence, sort_keys=True).encode())
    elif result.kind == "Unreadable":
        Path("reason").write_bytes(result.reason.encode())
    return result.kind


if __name__ == "__main__":
    print(run(sys.argv[1:], sys.stdin.buffer, sys.stdout.buffer), flush=True)
