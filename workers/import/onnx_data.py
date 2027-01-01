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
