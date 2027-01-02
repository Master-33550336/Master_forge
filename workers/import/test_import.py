"""Data-only tests. Framework executions run through the job supervisor."""
import io
import json
from pathlib import Path
import struct
import sys
import unittest
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import importer


def needs_worker_venv(test):
    """The worker runner reads this decorator directly from the test source."""
    return test


def file_bytes(header, data=b""):
    text = json.dumps(header).encode()
    text += b" " * (-len(text) % 8)
    return struct.pack("<Q", len(text)) + text + data


def linear_weights():
    # W = [[2, -1], [1, 3]], bias = [1, -2]
    return file_bytes({
        "weight": {"dtype": "F32", "shape": [2, 2], "data_offsets": [0, 16]},
        "bias": {"dtype": "F32", "shape": [2], "data_offsets": [16, 24]},
    }, struct.pack("<6f", 2, -1, 1, 3, 1, -2))


class ImportTests(unittest.TestCase):
    @needs_worker_venv
    def test_pinned_environment(self):
        tools = importer.environment()
        self.assertEqual(tools["interpreter"], sys.executable)
        self.assertEqual(tools["torch"], "2.15.0")
        self.assertEqual(tools["jax"], "0.12.1")
        self.assertEqual(tools["onnx"], "1.23.2")
        self.assertEqual(tools["onnxruntime"], "1.32.0")
        from unittest.mock import patch
        with patch("importlib.metadata.version", return_value="unexpected"):
            with self.assertRaisesRegex(importer.Refusal, "version"):
                importer.environment()

    @needs_worker_venv
    def test_linear_input(self):
        data = linear_weights()
        weights = importer.read_weights(data, len(data))
        self.assertEqual(weights["weight"]["shape"], [2, 2])
        self.assertEqual(weights["weight"]["dtype"], "F32")
        self.assertEqual(weights["bias"]["data"], struct.pack("<2f", 1, -2))
        with self.assertRaisesRegex(importer.Refusal, "budget"):
            importer.read_weights(data, len(data)-1)

    @needs_worker_venv
    def test_pickle_never_becomes_a_weight(self):
        # Pickled empty lists, protocols zero and four. Never unpickle.
        for data in (b"(lp0\n.", b"\x80\x04]\x94."):
            archive = io.BytesIO()
            with zipfile.ZipFile(archive, "w") as z:
                z.writestr("weight.safetensors", linear_weights())
                z.writestr("subdir/data.bin", data)
            for name, raw in [("a.pkl", data), ("a.safetensors", data),
                              ("model.zip", archive.getvalue())]:
                with self.subTest(name=name), self.assertRaisesRegex(
                        importer.Refusal, "safetensors"):
                    importer.read_weights(raw, len(raw))

    @needs_worker_venv
    def test_malformed_weights(self):
        bad = {"dtype": "F32", "shape": [1], "data_offsets": [0, 4]}
        for field, value in (("dtype", "BAD"), ("shape", [True]), ("shape", [2]),
                             ("data_offsets", [1, 5]), ("shape", [-1])):
            with self.subTest(field=field, value=value), self.assertRaises(importer.Refusal):
                importer.read_weights(file_bytes({"w": {**bad, field: value}}, bytes(4)), 512)
        for data in (b"", linear_weights()[:-1], linear_weights() + b".",
                     file_bytes({"w": bad}, struct.pack("<f", float("inf"))),
                     file_bytes({"w": bad}, struct.pack("<f", float("nan"))),
                     struct.pack("<Q", 15) + b'{"w":{},"w":{}}'):
            with self.subTest(size=len(data)), self.assertRaises(importer.Refusal):
                importer.read_weights(data, 512)

    @needs_worker_venv
    def test_header_only_is_inspection(self):
        data = linear_weights()
        header = data[:-24]
        result = importer.inspect_source(b'{"architectures":["Linear"]}', header, len(data))
        self.assertEqual(result.kind, "Inspected")
        self.assertEqual(result.coverage["tensors"]["weight"]["shape"], [2, 2])
        self.assertTrue(result.holes)
        self.assertEqual(result.tools["interpreter"], sys.executable)
        self.assertEqual(importer.inspect_source(b"[]", header, len(data)).kind, "Unreadable")
        self.assertEqual(importer.inspect_source(b"{}", header, len(data)+1).kind, "Unreadable")

    @needs_worker_venv
    def test_inspection_has_no_depth_or_authority(self):
        data = linear_weights()
        for config in (b'{"value":NaN}', b'{"value":1e999}', b'{"a":1,"a":2}'):
            result = importer.inspect_source(config, data[:-24], len(data))
            self.assertEqual(result.kind, "Unreadable")
            self.assertEqual(result.coverage, {})
            self.assertTrue(result.reason)
        inspected = importer.inspect_source(b"{}", data[:-24], len(data))
        self.assertTrue(inspected.reasons)
        self.assertFalse(hasattr(inspected, "depth_achieved"))

    @needs_worker_venv
    def test_weight_refusals(self):
        for dtype, words in (("BF16", b"\x80\x7f"), ("F16", b"\0\xfc"),
                             ("F64", struct.pack("<d", float("nan"))),
                             ("BOOL", b"\x02")):
            spec = {"dtype": dtype, "shape": [1], "data_offsets": [0, len(words)]}
            with self.subTest(dtype=dtype), self.assertRaises(importer.Refusal):
                importer.read_weights(file_bytes({"w": spec}, words), 512)
        for start in (0, 2, 5):
            entries = {name: {"dtype": "I32", "shape": [1],
                              "data_offsets": [at, at+4]}
                       for name, at in [("a", 0), ("b", start)]}
            with self.subTest(start=start), self.assertRaises(importer.Refusal):
                importer.read_weights(file_bytes(entries, bytes(4+start)), 512)

    def test_unearned_depth(self):
        for depth, label in ((1, "package"), (2, "graph"), (3, "root")):
            with self.subTest(depth=depth), self.assertRaisesRegex(importer.Refusal, label):
                importer.Captured({}, {"depth_achieved": depth})

    def test_wrong_environment_denies_before_framework_import(self):
        from unittest.mock import patch
        with patch("importlib.metadata.version", return_value="other"):
            result = importer.import_torch(None, None, None)
        self.assertEqual(result.kind, "Denied")
        self.assertEqual(result.coverage, {})
        self.assertEqual(result.tools["torch"], "other")
        self.assertNotIn("torch", sys.modules)

    @needs_worker_venv
    def test_linear_shape_checked_before_tensor_creation(self):
        good = linear_weights()
        bad = file_bytes({"weight": {"dtype": "F32", "shape": [1],
                                     "data_offsets": [0, 4]}}, bytes(4))
        for raw in [bad, good[:-1], b"\x80\x04]\x94."]:
            with self.subTest(size=len(raw)):
                result = importer.import_torch(importer.Linear(raw, len(raw)), [[2, -3]], None)
                self.assertEqual(result.kind, "Unreadable")
                self.assertEqual(result.coverage, {})
        self.assertNotIn("torch", sys.modules)

    def test_version_mismatch_keeps_tools_separate_from_reason(self):
        from unittest.mock import patch
        with patch("importlib.metadata.version", return_value="unexpected"):
            with self.assertRaises(importer.Refusal) as error:
                importer.read_weights(b"", 0)
        self.assertNotIn(sys.executable, str(error.exception))
        self.assertEqual(error.exception.tools["torch"], "unexpected")

    @needs_worker_venv
    def test_bad_reference_and_broken_header(self):
        result = importer.import_torch("module.from.request", None, None)
        self.assertEqual(result.kind, "Denied")
        self.assertNotIn("torch", sys.modules)
        for head in ({"__metadata__": [0]}, {"__metadata__": {"bad": 5}},
                     {"x": 1}, {"w": {"dtype": "U64", "data_offsets": [0, 0],
                                      "shape": [2**63, 0]}}):
            with self.subTest(head=head), self.assertRaises(importer.Refusal):
                importer.read_weights(file_bytes(head), 1024)
        with self.assertRaises(importer.Refusal):
            importer.ExtractedGraph(b"")
        with self.assertRaises(importer.Refusal):
            importer.Captured({}, {"depth_achieved": True})
