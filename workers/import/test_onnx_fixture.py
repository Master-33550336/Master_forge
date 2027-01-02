"""Construct only reviewed synthetic protobufs here. Never run a model."""
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_import import needs_worker_venv


class OnnxFixtureTests(unittest.TestCase):
    @needs_worker_venv
    def test_local_function_and_granted_slice(self):
        from onnx_fixture import fixture
        model, external = fixture()
        self.assertEqual(len(model.functions), 1)
        local = model.functions[0]
        call, = model.graph.node
        self.assertEqual((call.domain, call.op_type), (local.domain, local.name))
        self.assertEqual([node.op_type for node in local.node], ["Add", "Greater"])
        self.assertEqual(list(call.output), ["sum", "positive"])
        tensor, = model.graph.initializer
        self.assertFalse(tensor.HasField("raw_data"))
        attrs = {entry.key: entry.value for entry in tensor.external_data}
        self.assertEqual(attrs, {"location": "model.onnx_data", "offset": "4", "length": "8"})
        self.assertEqual(struct.unpack("<2f", external[attrs["location"]][4:12]), (-3, 2))

    @needs_worker_venv
    def test_external_bytes_come_only_from_granted_slices(self):
        from onnx_fixture import fixture
        from onnx_data import external_span
        from importer import Refusal
        model, blobs = fixture()
        tensor, = model.graph.initializer
        span = external_span(tensor, blobs)
        self.assertIs(span.obj, blobs["model.onnx_data"])
        self.assertEqual(struct.unpack("<2f", span), (-3, 2))
        for bad in ({}, {"other": blobs["model.onnx_data"]},
                    {"model.onnx_data": bytes(11)},
                    {"model.onnx_data": bytearray(16)}):
            with self.subTest(bad=bad), self.assertRaises(Refusal):
                external_span(tensor, bad)
        del tensor.external_data[1:]
        self.assertEqual(external_span(tensor, {"model.onnx_data": bytes(8)}), bytes(8))
        with self.assertRaises(Refusal):
            external_span(tensor, blobs)

    @needs_worker_venv
    def test_bad_external_metadata(self):
        from importer import Refusal
        from onnx_fixture import fixture
        from onnx_data import external_span
        for key, value in (("offset", "-1"), ("offset", "9"), ("length", "9"),
                           ("length", "-2"), ("length", "0"), ("length", "1_0"),
                           ("location", "../model.onnx_data"), ("offset", "1e6")):
            model, blobs = fixture()
            tensor, = model.graph.initializer
            next(e for e in tensor.external_data if e.key == key).value = value
            with self.subTest(key=key, value=value), self.assertRaises(Refusal):
                external_span(tensor, blobs)
        for key in ("offset", "location", "basepath", "unknown"):
            model, blobs = fixture()
            tensor, = model.graph.initializer
            tensor.external_data.add(key=key, value="4")
            with self.subTest(key=key), self.assertRaises(Refusal):
                external_span(tensor, blobs)

    @needs_worker_venv
    def test_external_size_and_payload_exclusivity(self):
        from importer import Refusal
        from onnx_fixture import fixture
        from onnx_data import external_span
        for change in ("shape", "negative", "inline", "typed", "segment", "location"):
            model, blobs = fixture()
            tensor, = model.graph.initializer
            if change == "shape":
                tensor.dims[0] = 3
            elif change == "negative":
                tensor.dims[0] = -2
            elif change == "inline":
                tensor.raw_data = bytes(8)
            elif change == "typed":
                tensor.float_data.extend([1.0, 2.0])
            elif change == "segment":
                tensor.segment.begin = 0
            else:
                tensor.ClearField("data_location")
            with self.subTest(change=change), self.assertRaises(Refusal):
                external_span(tensor, blobs)

    @needs_worker_venv
    def test_non_byte_aligned_and_empty_tensors(self):
        from importer import Refusal
        from onnx_fixture import fixture
        from onnx_data import external_span
        model, _ = fixture()
        from onnx import TensorProto as T
        tensor, = model.graph.initializer
        del tensor.external_data[1:]
        for kind, shape, size in [(T.UINT2, [5], 2), (T.INT4, [3], 2),
                                  (T.FLOAT6E2M3, [3], 3), (T.FLOAT, [], 4),
                                  (T.INT64, [7, 0], 0)]:
            tensor.data_type = kind
            tensor.dims[:] = shape
            with self.subTest(kind=kind, shape=shape):
                data = {"model.onnx_data": bytes(size)}
                self.assertEqual(len(external_span(tensor, data)), size)
                with self.assertRaises(Refusal):
                    external_span(tensor, {"model.onnx_data": bytes(size + 1)})
        for kind in [T.STRING, T.UNDEFINED]:
            tensor.data_type = kind
            with self.subTest(kind=kind), self.assertRaises(Refusal):
                external_span(tensor, {"model.onnx_data": b""})

    @needs_worker_venv
    def test_bad_backing_cannot_be_hidden_by_a_readonly_view(self):
        from importer import Refusal
        from onnx_fixture import fixture
        from onnx_data import external_span
        model, _ = fixture()
        tensor, = model.graph.initializer
        for blob in [None, memoryview(bytearray(16)).toreadonly(), memoryview(bytes(32))[::2]]:
            with self.subTest(blob=blob), self.assertRaises(Refusal):
                external_span(tensor, {"model.onnx_data": blob})

    @needs_worker_venv
    def test_staged_map_requires_read_only_access(self):
        import mmap
        import tempfile
        from importer import Refusal
        from onnx_fixture import fixture
        from onnx_data import external_span
        model, blobs = fixture()
        tensor, = model.graph.initializer
        name = "model.onnx_data"
        with tempfile.TemporaryFile(dir=Path(__file__).resolve().parent) as file:
            file.write(blobs[name])
            file.flush()
            with mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as mapped:
                with external_span(tensor, {name: mapped}) as span:
                    self.assertEqual(span, blobs[name][4:12])
            with mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_WRITE) as mapped:
                with self.assertRaises(Refusal):
                    external_span(tensor, {name: mapped})
