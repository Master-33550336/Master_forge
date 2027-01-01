"""Check the private Python adapter before any parser is invoked."""
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))


class ShimTests(unittest.TestCase):
    def test_mismatch_stops_before_parsing(self):
        from onnx_shim import run
        from io import BytesIO
        with patch("onnx_shim.import_onnx", side_effect=AssertionError):
            observed = BytesIO()
            self.assertEqual(run([], BytesIO(b"deny\n"), observed), "Denied")
            self.assertIn(sys.executable.encode(), observed.getvalue())
            observed = BytesIO()
            with patch("importlib.metadata.version", return_value="wrong"):
                self.assertEqual(run([], BytesIO(b"go\n"), observed), "Denied")
            self.assertIn(b"wrong", observed.getvalue())
