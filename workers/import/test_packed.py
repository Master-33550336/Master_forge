"""Test the file boundary. The daemon verifies layouts before admission."""
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from importer import Refusal, read_weights
from test_import import file_bytes, needs_worker_venv


class PackedTests(unittest.TestCase):
    @needs_worker_venv
    def test_layout_vectors_through_shard(self):
        from packed import stage_read, stage_write
        vectors = Path(__file__).resolve().parents[2] / "schemas/air-se3/vectors/layouts.jsonl"
        for line in vectors.read_text().splitlines():
            row = json.loads(line)
            with self.subTest(row=row["id"]):
                original = bytes.fromhex(row["stored"])
                record = bytes.fromhex(row["hex"])
                shard, layouts = stage_write({"w": (original, record)}, 4096)
                tensor = read_weights(shard, len(shard))["w"]
                self.assertEqual(tensor["dtype"], "U8")
                self.assertEqual(tensor["data"], original)
                self.assertEqual(layouts, {"w": record})
                self.assertEqual(stage_read(shard, layouts, len(shard)),
                                 {"w": (original, record)})

    @needs_worker_venv
    def test_bad_shard_or_binding(self):
        from packed import stage_read, stage_write
        u8 = {"dtype": "U8", "shape": [2], "data_offsets": [0, 2]}
        payload = file_bytes({"w": u8}, b"\0\1")
        for layout in ({}, {"v": b"record"}, {"w": b""}):
            with self.subTest(layout=layout), self.assertRaises(Refusal):
                stage_read(payload, layout, len(payload))
        other = file_bytes({"w": {**u8, "dtype": "I8"}}, b"\0\1")
        with self.assertRaisesRegex(Refusal, "U8"):
            stage_read(other, {"w": b"record"}, len(other))
        with self.assertRaisesRegex(Refusal, "budget"):
            stage_write({"w": (b"\0", b"record")}, 1)
        with self.assertRaises(Refusal):
            stage_write({"w": (b"\0", b"")}, 1000)

    @needs_worker_venv
    def test_reserved_name_and_bad_payloads(self):
        from packed import stage_write
        for weights in [{}, {"__metadata__": (b"\0", b"record")},
                        {"": (b"\0", b"record")}, {"w": (5, b"record")},
                        {"w": (b"123",)}, {"w": None}]:
            with self.subTest(weights=weights), self.assertRaises(Refusal):
                stage_write(weights, 128)
        with self.assertRaisesRegex(Refusal, "budget"):
            stage_write({"w": (b"012", b"record")}, 2)
