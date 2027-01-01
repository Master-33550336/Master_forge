"""Resolve ONNX tensor references against the worker's already granted blobs."""
from mmap import mmap

from importer import Refusal


def _check_size(tensor, size):
    from onnx import TensorProto as T, helper

    kind = tensor.data_type
    if kind == T.STRING:
        raise Refusal("ONNX strings cannot use raw bytes. Supply a typed tensor.")
    if kind in (T.UINT2, T.INT2):
        bits = 2
    elif kind in (T.UINT4, T.INT4, T.FLOAT4E2M1):
        bits = 4
    elif kind in (T.FLOAT6E2M3, T.FLOAT6E3M2):
        bits = 6
    else:
        try:
            bits = helper.tensor_dtype_to_np_dtype(kind).itemsize * 8
        except KeyError as exc:
            raise Refusal("Unknown external tensor type. Check the ONNX type.") from exc
    if any(d < 0 for d in tensor.dims):
        raise Refusal("Negative tensor dimension. Supply a concrete initializer shape.")
    count = 0 if 0 in tensor.dims else 1
    for d in tensor.dims:
        count *= d
        if count * bits > size * 8:
            break
    if (count * bits + 7) // 8 != size:
        raise Refusal("External byte count differs from the tensor type and shape. Check the slice.")


def external_span(tensor, blobs):
    """Return a read-only view. Never resolve a model-supplied location on disk."""
    from onnx.external_data_helper import ExternalDataInfo, uses_external_data

    if (not uses_external_data(tensor) or tensor.HasField("segment")
            or tensor.HasField("raw_data") or tensor.float_data or tensor.double_data
            or tensor.int32_data or tensor.int64_data or tensor.uint64_data or tensor.string_data):
        raise Refusal("Supply one complete external tensor without inline or segmented data.")
    seen = set()
    for entry in tensor.external_data:
        if entry.key in seen or entry.key not in ("location", "offset", "length"):
            raise Refusal("Unsupported or duplicate external field. Check the ONNX export.")
        if entry.key != "location" and not (entry.value.isascii() and entry.value.isdecimal()):
            raise Refusal("Check the external offset and length. Use nonnegative decimal integers.")
        seen.add(entry.key)
    try:
        info = ExternalDataInfo(tensor)
    except ValueError as exc:
        raise Refusal("Invalid external tensor bounds. Check the offset and length.") from exc
    if not info.location or info.location not in blobs:
        raise Refusal("External tensor data unavailable. Grant the named blob for this import.")
    try:
        blob = memoryview(blobs[info.location])
        # A read-only view of mutable storage still changes with that storage.
        # The caller must hold the staged input grant for the lifetime of the map.
        if (type(blob.obj) not in (bytes, mmap) or not memoryview(blob.obj).readonly
                or not blob.c_contiguous):
            raise TypeError
        blob = blob.cast("B")
    except (TypeError, ValueError, BufferError) as exc:
        raise Refusal("Supply immutable bytes or a read-only staged file map.") from exc
    start = info.offset or 0
    size = len(blob) - start if info.length is None else info.length
    if start > len(blob) or size > len(blob) - start:
        raise Refusal("External tensor exceeds its granted blob. Check the offset and length.")
    _check_size(tensor, size)
    return blob[start:start + size]


def _messages(root, depth):
    """Include subgraphs, sparse tensors, defaults and function attributes."""
    stack = [(root, depth)]
    while stack:
        item, left = stack.pop()
        if left <= 0:
            raise Refusal("ONNX nesting exceeds the graph depth budget. Reduce nesting.")
        yield item
        for field, value in item.ListFields():
            if field.message_type is not None:
                if field.is_repeated:
                    stack.extend((entry, left - 1) for entry in value)
                else:
                    stack.append((value, left - 1))


def _function_key(node):
    return node.domain, node.op_type, node.overload


def _bound_expansion(model, depth, budget):
    from onnx import NodeProto
    functions = {(f.domain, f.name, f.overload): f for f in model.functions}
    if len(functions) != len(model.functions):
        raise Refusal("Duplicate ONNX function. Give each definition a unique name.")
    costs = {}

    def cost(key, active):
        if key in active or len(active) >= depth:
            raise Refusal("Recursive or deep local function. Supply a bounded graph.")
        if key not in costs:
            fn = functions[key]
            if fn.attribute or fn.attribute_proto:
                raise Refusal("Export local functions without attribute substitution.")
            size, height = fn.ByteSize(), 1
            for item in _messages(fn, depth):
                if isinstance(item, NodeProto) and _function_key(item) in functions:
                    amount, levels = cost(_function_key(item), active | {key})
                    size += amount
                    height = max(height, levels + 1)
                    if size > budget or height > depth:
                        raise Refusal("Local function expansion exceeds the graph budget.")
            costs[key] = size, height
        return costs[key]

    for key in functions:
        cost(key, set())
    size = model.graph.ByteSize()
    for node in _messages(model.graph, depth):
        if isinstance(node, NodeProto) and _function_key(node) in costs:
            size += costs[_function_key(node)][0]
            if size > budget:
                raise Refusal("Local function expansion exceeds the graph budget.")
    return functions


def _check_structure(model, blobs, depth):
    """Check the topology without letting the checker resolve external paths.

    In the checker copy only, external initializers become typed input ports.
    Preserve all original references in the graph returned by the worker.
    """
    from onnx import TensorProto, checker, helper
    copy = type(model)()
    copy.CopyFrom(model)
    graph = copy.graph
    inputs = {port.name: port for port in graph.input}
    seen = set()
    count = size = 0
    keep = []
    for tensor in graph.initializer:
        if not tensor.name or tensor.name in seen:
            raise Refusal("Supply unique, nonempty initializer names.")
        seen.add(tensor.name)
        if tensor.data_location != TensorProto.EXTERNAL:
            keep.append(tensor)
            continue
        with external_span(tensor, blobs) as view:
            size += len(view)
        count += 1
        port = helper.make_tensor_value_info(tensor.name, tensor.data_type, tensor.dims)
        if tensor.name in inputs:
            if inputs[tensor.name].type != port.type:
                raise Refusal("Match the external initializer type to its input.")
        else:
            graph.input.append(port)
    if count:
        del graph.initializer[:]
        graph.initializer.extend(keep)
    for item in _messages(copy, depth):
        if isinstance(item, TensorProto) and (item.external_data or
                                              item.data_location == TensorProto.EXTERNAL):
            raise Refusal("Supply external data only for top-level initializers.")
    # A failed schema lookup does not erase the graph. In the topology
    # view only, give unknown nodes an unregistered domain. ONNX still
    # checks their attributes, graph order, inputs and outputs. Keep known
    # schemas (including incompatible versions) subject to the full checker.
    from onnx import GraphProto, defs
    opsets = {entry.domain: entry.version for entry in copy.opset_import}
    local = {(fn.domain, fn.name, fn.overload) for fn in copy.functions}
    unknown = []
    pending = []
    domains = set(opsets)
    for graph_index, region in enumerate(m for m in _messages(graph, depth)
                                         if isinstance(m, GraphProto)):
        for index, node in enumerate(region.node):
            domain = node.domain
            domains.add(domain)
            version = opsets.get(domain)
            if version is None and domain == "":
                version = opsets.get("ai.onnx")
            if version is None or _function_key(node) in local:
                continue
            if not defs.has(node.op_type, domain):
                site = {"node": index, "domain": domain, "op": node.op_type, "version": version}
                if graph_index:
                    site["subgraph"] = graph_index
                unknown.append(site)
                pending.append(node)
    if pending:
        marker = "unresolved"
        while marker in domains:
            marker += "_"
        copy.opset_import.add(domain=marker, version=1)
        for node in pending:
            node.domain = marker
    checker.check_model(copy)
    return count, size, unknown


def import_onnx(raw, *, blobs, budget, depth):
    """Extract a bounded ONNX graph from bytes. Never execute operators."""
    from importer import Captured, Denied, ExtractedGraph, Unreadable, VersionMismatch, environment
    try:
        tools = environment()
    except VersionMismatch as exc:
        return Denied(exc.tools, str(exc))
    from google.protobuf.message import DecodeError
    from onnx import NodeProto, checker, inliner, load_model_from_string
    try:
        if type(raw) is not bytes or not 0 < len(raw) <= budget:
            raise Refusal("Supply nonempty ONNX bytes within the graph budget.")
        model = load_model_from_string(raw)
        if not model.HasField("graph") or model.training_info:
            raise Refusal("Supply a single ONNX inference graph.")
        functions = _bound_expansion(model, depth, budget)
        count, size, unknown = _check_structure(model, blobs, depth)
        if functions:
            model = inliner.inline_local_functions(model)
            if model.functions or any(isinstance(n, NodeProto) and _function_key(n) in functions
                                      for n in _messages(model, depth)):
                raise Refusal("Unexpanded local call. Export with matching opsets.")
            new_count, new_size, unknown = _check_structure(model, blobs, depth)
            if (new_count, new_size) != (count, size):
                raise Refusal("Expansion changed external weights. Check the graph.")
        encoded = model.SerializeToString()
        if len(encoded) > budget:
            raise Refusal("Expanded ONNX graph exceeds the byte budget.")
    except Refusal as exc:
        return Unreadable(tools, str(exc))
    except (DecodeError, checker.ValidationError, RuntimeError, ValueError, OverflowError) as exc:
        return Unreadable(tools, f"{type(exc).__name__}: check ONNX structure and opsets.")
    graph = model.graph
    holes = ["weight admission", "operation mapping", "validated AIR root"]
    reasons = ["Checked graph structure and granted spans only. No execution."]
    if unknown:
        holes.append("unresolved ONNX schemas")
        reasons.append("Nodes with no ONNX schema have topology only. Supply their contracts.")
    return Captured(tools, {
        "depth_achieved": 2, "graph": ExtractedGraph(encoded),
        "coverage": {"nodes": len(graph.node), "inputs": len(graph.input),
                     "outputs": len(graph.output), "initializers": len(graph.initializer),
                     "external_tensors": count, "external_bytes": size,
                     "local_functions": len(functions), "unknown_schemas": unknown},
        "capabilities": {"forward": False, "verified": False,
                         "differentiable": {"Denied": "No gradient probe."}},
        "original_executed": False,
        "holes": holes, "reasons": reasons,
    })
