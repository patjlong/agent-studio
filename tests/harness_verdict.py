"""A confident final answer must not override an incomplete harness verdict."""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import tempfile
import subprocess
import sys
import unittest

spec = importlib.util.spec_from_file_location("verdict", Path(__file__).resolve().parents[1] / "scripts/harness_verdict.py")
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class VerdictTests(unittest.TestCase):
    def test_unicode_output_survives_a_windows_legacy_encoding(self):
        with tempfile.TemporaryDirectory(prefix="hybrid-verdict-") as directory:
            root = Path(directory).resolve()
            assert root.parent == Path(tempfile.gettempdir()).resolve() and root.name.startswith("hybrid-verdict-")
            code = 'import sys; from harness_verdict import configure_stdio,finish; configure_stdio(); sys.exit(finish({"completed":True,"final_response":"\\u2192 \\u4e2d \\U0001f600"},sys.argv[1]))'
            result = subprocess.run([sys.executable, "-c", code, str(root / "request.txt")],
                cwd=Path(__file__).resolve().parents[1] / "scripts", env={**os.environ, "PYTHONIOENCODING": "cp1252"}, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.decode("utf-8").strip(), "\u2192 \u4e2d \U0001f600")

    def test_incomplete_or_missing_verdict_is_not_success(self):
        with tempfile.TemporaryDirectory(prefix="hybrid-verdict-") as directory:
            root = Path(directory).resolve()
            assert root.parent == Path(tempfile.gettempdir()).resolve() and root.name.startswith("hybrid-verdict-")
            for result in ({"completed": False}, {}, {"completed": True, "partial": True}, {"completed": True, "error": "failed"}):
                result["final_response"] = "Everything succeeded."
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(worker.finish(result, root / "request.txt"), 1)
                receipt = json.loads((root / "harness-receipt.json").read_text())
                self.assertEqual(receipt["completed"], result.get("completed"))
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(worker.finish({"completed": True, "final_response": "Result"}, root / "request.txt"), 0)


if __name__ == "__main__":
    unittest.main()
