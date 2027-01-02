"""Read authorized model data. No dynamic source loading or archive extraction."""
from dataclasses import dataclass, field
import importlib.metadata
import json
import math
import struct
import sys


PINS = {"torch": "2.15.0", "jax": "0.12.1", "onnx": "1.23.2",
        "onnxruntime": "1.32.0", "safetensors": "0.8.0"}


class Refusal(ValueError):
    pass


class VersionMismatch(Refusal):
    def __init__(self, tools, wrong):
        super().__init__("Use the pinned worker environment. Wrong version of "
                         + ", ".join(wrong))
        self.tools = tools


def environment():
    tools = {"interpreter": sys.executable, "python": sys.version.split()[0]}
    for package, expected in PINS.items():
        try:
            tools[package] = importlib.metadata.version(package)
        except importlib.metadata.PackageNotFoundError:
            tools[package] = None
    wrong = [k for k, v in PINS.items() if tools[k] != v]
    if wrong:
        raise VersionMismatch(tools, wrong)
    return tools


# Worker-local evidence. The controller constructs the canonical ImportResult.
@dataclass(frozen=True)
class Denied:
    tools: dict
    reason: str
    kind = "Denied"
    coverage: dict = field(default_factory=dict, init=False)


@dataclass(frozen=True)
class Unreadable:
    tools: dict
    reason: str
    kind = "Unreadable"
    coverage: dict = field(default_factory=dict, init=False)


@dataclass(frozen=True)
class ClaimOnly:
    tools: dict
    source: str
    kind = "ClaimOnly"


@dataclass(frozen=True)
class Inspected:
    tools: dict
    coverage: dict
    holes: tuple[str, ...]
    reasons: tuple[str, ...]
    kind = "Inspected"


@dataclass(frozen=True)
class Captured:
    tools: dict
    record: dict
    kind = "Captured"

    def __post_init__(self):
        # This worker can establish extraction only. The package admission
        # and validated root belong to the corresponding trusted checks.
        depth = self.record.get("depth_achieved")
        if type(depth) is not int or depth not in (1, 2, 3):
            raise Refusal("Invalid depth. Report the achieved import depth.")
        if depth == 1:
            raise Refusal("Obtain package and interface admission before claiming depth 1.")
        if depth == 3:
            raise Refusal("Obtain a validated AIR root before claiming depth 3.")
        if not isinstance(self.record.get("graph"), ExtractedGraph):
            raise Refusal("Extract a graph before claiming depth 2.")


ImportResult = Denied | Unreadable | ClaimOnly | Inspected | Captured


def _finite(text):
    value = float(text)
    if not math.isfinite(value):
        raise Refusal("Supply finite JSON numbers.")
    return value


def _unique(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise Refusal("Duplicate field. Supply a single value for each name.")
    return obj


def _object(raw):
    try:
        obj = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique,
                         parse_constant=_finite, parse_float=_finite)
    except (ValueError, RecursionError) as exc:
        raise Refusal("Invalid JSON. Supply a UTF-8 object with unique fields.") from exc
    if not isinstance(obj, dict):
        raise Refusal("Expected a JSON object. Check the supplied file.")
    return obj


# Width in bytes for byte-aligned tensor types. Packed codes use U8.
_WIDTH = {"BOOL": 1, "BF16": 2, "F16": 2, "F32": 4, "F64": 8,
          **{f"{kind}{bits}": bits // 8 for kind in "IU" for bits in (8, 16, 32, 64)}}
_INVALID = "Invalid weight data. Supply a complete safetensors file, never pickle or archives."


def _header(prefix, length):
    """Inspect only the header, including its byte ranges against the file size."""
    if (len(prefix) < 9 or prefix[8] != 123 or
            int.from_bytes(prefix[:8], "little") != len(prefix) - 8):
        raise Refusal(_INVALID)
    tensors = _object(prefix[8:])
    metadata = tensors.pop("__metadata__", {})
    if not isinstance(metadata, dict) or not all(isinstance(s, str) for s in metadata.values()):
        raise Refusal(_INVALID)
    spans = []
    for name, tensor in tensors.items():
        if not isinstance(tensor, dict) or set(tensor) != {"dtype", "shape", "data_offsets"}:
            raise Refusal(_INVALID)
        dtype, shape, offsets = tensor["dtype"], tensor["shape"], tensor["data_offsets"]
        if (not name or not isinstance(dtype, str) or dtype not in _WIDTH
                or not isinstance(shape, list) or not isinstance(offsets, list)
                or len(offsets) != 2
                or any(type(n) is not int or not 0 <= n < 2**64 for n in shape + offsets)):
            raise Refusal(_INVALID)
        start, end = offsets
        size = _WIDTH[dtype]
        for dim in shape:
            size *= dim
            if size >= 2**64:
                raise Refusal(_INVALID)
        if end - start != size:
            raise Refusal(_INVALID)
        spans.append((start, end))
    cursor = 0
    for start, end in sorted(spans):
        if start != cursor:
            raise Refusal(_INVALID)
        cursor = end
    if len(prefix) + cursor != length:
        raise Refusal(_INVALID)
    return tensors


def inspect_source(config, prefix, file_size):
    """Inspect granted config and header bytes without loading model code or tensors."""
    try:
        tools = environment()
    except VersionMismatch as exc:
        return Denied(exc.tools, str(exc))
    try:
        declared = _object(config)
        tensors = _header(prefix, file_size)
    except Refusal as exc:
        return Unreadable(tools, str(exc))
    coverage = {"config": declared, "tensors": tensors}
    return Inspected(tools, coverage, ("weight values", "graph", "AIR root"), (
        "Only the config and weight header were inspected. Tensor values are unchecked.",
        "No authorized model execution, extracted graph or validated AIR root.",
    ))


def read_weights(data, budget):
    """Consume a complete shard within the supplied byte grant. Never infer by suffix."""
    environment()
    if type(budget) is not int or len(data) > budget:
        raise Refusal("Weight data exceeds the byte budget. Request a larger grant.")
    end = 8 + int.from_bytes(data[:8], "little")
    _header(data[:end], len(data))
    from safetensors import SafetensorError, deserialize
    try:
        weights = dict(deserialize(data))
    except (SafetensorError, OverflowError) as exc:
        raise Refusal(_INVALID) from exc
    for tensor in weights.values():
        dtype, raw = tensor["dtype"], tensor["data"]
        if dtype == "BOOL" and any(x > 1 for x in raw):
            raise Refusal("Invalid Boolean weight. Use bytes 0 or 1.")
        if dtype == "BF16":
            finite = all(word & 0x7f80 != 0x7f80 for word, in struct.iter_unpack("<H", raw))
        elif dtype.startswith("F"):
            fmt = {"F16": "<e", "F32": "<f", "F64": "<d"}[dtype]
            finite = all(math.isfinite(x) for x, in struct.iter_unpack(fmt, raw))
        else:
            continue
        if not finite:
            raise Refusal("Nonfinite weight. Supply finite tensor values.")
    return weights


@dataclass(frozen=True)
class ExtractedGraph:
    data: bytes

    def __post_init__(self):
        if not self.data:
            raise Refusal("Extract a nonempty graph before claiming depth 2.")


@dataclass(frozen=True)
class Linear:
    """Repository fixture with supplied safetensors, no caller-provided code."""
    weights: bytes
    budget: int


def _linear(ref):
    weights = read_weights(ref.weights, ref.budget)
    if set(weights) != {"weight", "bias"}:
        raise Refusal("Supply a weight matrix and bias vector for the linear layer.")
    w, b = weights["weight"], weights["bias"]
    if (w["dtype"] != "F32" or b["dtype"] != "F32" or len(w["shape"]) != 2
            or 0 in w["shape"] or b["shape"] != w["shape"][:1]):
        raise Refusal("Supply an F32 matrix and an F32 bias matching its output width.")
    import torch
    out_features, in_features = w["shape"]
    layer = torch.nn.Linear(in_features, out_features, device="meta")
    state = {k: torch.frombuffer(v["data"], dtype=torch.float32).reshape(v["shape"])
             for k, v in weights.items()}
    layer.load_state_dict(state, strict=True, assign=True)
    return layer


# JOIN: wire the supervised torch fixture into the import worker dispatcher.
def import_torch(module_ref, example, dims) -> ImportResult:
    try:
        tools = environment()
    except VersionMismatch as exc:
        return Denied(exc.tools, str(exc))
    if type(module_ref) is not Linear:
        return Denied(tools, "Use a reviewed module in the supervised worker.")
    try:
        model = _linear(module_ref)
    except Refusal as exc:
        return Unreadable(tools, str(exc))

    import torch
    from torch._export.serde.serialize import ExportedProgramSerializer, _to_json_bytes
    try:
        x = torch.tensor(example, dtype=torch.float32)
        original = model(x)
        ep = torch.export.export(model, (x,), dynamic_shapes=dims, strict=True)
        # Preserve training IR. Serialize only the graph, never a Python object,
        # checkpoint or archive. The weights remain in the supplied shard.
        graph = ExportedProgramSerializer().serialize(
            ep, serialize_state_dict=False, serialize_constants=False,
            serialize_example_inputs=False).exported_program
        encoded = _to_json_bytes(graph)
        exported = ep.module()(x)
    except (TypeError, ValueError, RuntimeError, OverflowError) as exc:
        return Inspected(tools, {"module": "Linear"}, ("export or replay",),
                         (f"{type(exc).__name__}: check the example and shape constraints.",))
    equal = (original.dtype == exported.dtype and torch.equal(original, exported)
             and bool(torch.isfinite(original).all()))
    return Captured(tools, {
        "depth_achieved": 2, "source": "Linear", "graph": ExtractedGraph(encoded),
        "coverage": {"nodes": len(ep.graph.nodes)},
        "provenance": {"exporter": "torch.export", "strict": True, "tools": tools},
        "capabilities": {"forward": False, "verified": False,
                         "differentiable": {"Denied": "No gradient probe."}},
        "original_executed": True,
        "opaque_boundaries": [], "holes": ["validated AIR root"],
        "guards": {"shape": list(x.shape), "dtype": str(x.dtype),
                   "ranges": str(ep.range_constraints)},
        "reasons": ["Export comparison only. No AIR execution checked."],
        "comparison": {"example": x.tolist(), "original": original.tolist(),
                       "exported": exported.tolist(), "equal": equal},
    })
