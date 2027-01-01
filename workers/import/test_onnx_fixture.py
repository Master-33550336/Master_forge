"""Construct only reviewed synthetic protobufs here. Never run a model."""
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))


class OnnxFixtureTests(unittest.TestCase):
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
