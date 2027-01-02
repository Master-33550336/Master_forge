"""In-memory graphs only. No framework execution or foreign source."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_import import needs_worker_venv
from onnx_fixture import fixture
from onnx_data import import_onnx


def capture(model, data, budget=1 << 20, depth=32):
    return import_onnx(model.SerializeToString(), blobs=data, budget=budget, depth=depth)


class GraphTests(unittest.TestCase):
    @needs_worker_venv
    def test_expanded_graph_keeps_ports_and_external_binding(self):
        model, data = fixture()
        from onnx import load_model_from_string
        result = capture(model, data)
        self.assertEqual(result.kind, "Captured", result)
        record = result.record
        self.assertEqual(record["depth_achieved"], 2)
        expanded = load_model_from_string(record["graph"].data)
        self.assertFalse(expanded.functions)
        self.assertEqual([n.op_type for n in expanded.graph.node], ["Add", "Greater"])
        self.assertEqual([v.name for v in expanded.graph.output], ["sum", "positive"])
        self.assertEqual(expanded.graph.initializer, model.graph.initializer)
        self.assertEqual(record["coverage"]["external_bytes"], 8)
        self.assertFalse(record["original_executed"])
        self.assertFalse(record["capabilities"]["forward"])
        self.assertIn("Denied", record["capabilities"]["differentiable"])
        self.assertTrue(record["holes"])

    @needs_worker_venv
    def test_bad_graph_and_grants_never_capture(self):
        model, data = fixture()
        for bad in ({}, {"model.onnx_data": bytes(11)}, {"no": bytes(16)}):
            self.assertEqual(capture(model, bad).kind, "Unreadable")
        self.assertEqual(capture(model, data, 1).kind, "Unreadable")
        self.assertEqual(capture(model, data, depth=1).kind, "Unreadable")
        for raw in (b"", b"\x80\x04]\x94.", b"\x00"):
            self.assertEqual(import_onnx(raw, blobs={}, budget=100, depth=32).kind, "Unreadable")
        model.graph.node[0].input[0] = "undefined"
        self.assertEqual(capture(model, data).kind, "Unreadable")

    @needs_worker_venv
    def test_recursive_or_duplicate_function_is_refused_before_inlining(self):
        from unittest.mock import patch
        model, data = fixture()
        with patch("onnx.inliner.inline_local_functions", side_effect=AssertionError):
            model.functions.append(model.functions[0])
            self.assertEqual(capture(model, data).kind, "Unreadable")
            del model.functions[-1]
            model.functions[0].node[0].CopyFrom(model.graph.node[0])
            self.assertEqual(capture(model, data).kind, "Unreadable")

    @needs_worker_venv
    def test_no_external_lookup_in_attributes(self):
        model, data = fixture()
        from onnx import helper
        model.graph.node.append(helper.make_node("Constant", [], ["extra"],
                                                 value=model.graph.initializer[0]))
        self.assertEqual(capture(model, data).kind, "Unreadable")

    @needs_worker_venv
    def test_inline_graph_and_budgeted_expansion(self):
        model, data = fixture()
        from onnx import helper
        weight = model.graph.initializer[0]
        weight.ClearField("external_data")
        weight.ClearField("data_location")
        weight.raw_data = bytes(8)
        self.assertEqual(capture(model, {}).kind, "Captured")
        for i in range(30):
            model.graph.node.append(helper.make_node("OffsetAndCompare",
                ["input", "weight", "zero"], [f"s{i}", f"p{i}"], domain="fixture"))
        self.assertEqual(capture(model, data, model.ByteSize()).kind, "Unreadable")

    @needs_worker_venv
    def test_unknown_schema_is_a_hole_without_rewriting_the_source(self):
        model, data = fixture()
        from onnx import helper, load_model_from_string
        del model.functions[:]
        del model.graph.node[:]
        model.opset_import[0].version = 21
        model.graph.node.extend([
            helper.make_node("SimplifiedLayerNormalization", ["input", "weight"], ["sum"]),
            helper.make_node("Greater", ["sum", "zero"], ["positive"]),
        ])
        result = capture(model, data)
        self.assertEqual(result.kind, "Captured", result)
        record = result.record
        self.assertEqual(load_model_from_string(record["graph"].data), model)
        self.assertEqual(record["coverage"]["unknown_schemas"],
                         [{"node": 0, "domain": "", "op": "SimplifiedLayerNormalization",
                           "version": 21}])
        self.assertIn("unresolved ONNX schemas", record["holes"])
        self.assertFalse(record["capabilities"]["forward"])
        model.graph.node[0].input[0] = "missing"
        self.assertEqual(capture(model, data).kind, "Unreadable")
        model.graph.node[0].input[0] = "input"
        model.graph.node[1].input.pop()
        self.assertEqual(capture(model, data).kind, "Unreadable")
        model.graph.node[0].domain = "no_import"
        self.assertEqual(capture(model, data).kind, "Unreadable")
