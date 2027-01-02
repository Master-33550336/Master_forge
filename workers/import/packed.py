"""Stage packed U8 tensors and their separate packed_layout@1 records.

These are untrusted file candidates in both directions. Admission belongs to
the daemon, which uses the store's layout checker on the exact tensor bytes.
"""
from importer import Refusal, environment, read_weights


def _require_pair(port, record):
    if (type(port) is not str or not port or port == "__metadata__"
            or type(record) is not bytes or not record):
        raise Refusal("Supply a tensor name and its packed_layout@1 bytes.")


def stage_read(shard, layouts, budget):
    tensors = read_weights(shard, budget)
    if not layouts or tensors.keys() != layouts.keys():
        raise Refusal("Match each packed tensor to its layout by name.")
    result = {}
    for port, record in layouts.items():
        _require_pair(port, record)
        if tensors[port]["dtype"] != "U8":
            raise Refusal("Use a U8 tensor for packed codes.")
        result[port] = (bytes(tensors[port]["data"]), record)
    return result


def stage_write(weights, budget):
    environment()
    import numpy as np
    from safetensors.numpy import save

    if not isinstance(weights, dict) or not weights:
        raise Refusal("Supply packed weights and their layouts.")
    tensors = {}
    layouts = {}
    size = 0
    for port, pair in weights.items():
        if not isinstance(pair, tuple) or len(pair) != 2:
            raise Refusal("Supply each weight as packed bytes paired with a layout.")
        stored, record = pair
        _require_pair(port, record)
        if type(stored) is not bytes:
            raise Refusal("Supply packed codes as bytes.")
        size += len(stored)
        if type(budget) is not int or size > budget:
            raise Refusal("Packed weights exceed the byte budget. Request a larger grant.")
        tensors[port] = np.frombuffer(stored, dtype=np.uint8)
        layouts[port] = record
    shard = save(tensors)
    if len(shard) > budget:
        raise Refusal("The shard including its header exceeds the byte budget.")
    return shard, layouts
