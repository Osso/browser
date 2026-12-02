import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("perf.py")


class PerformanceProbeTest(unittest.TestCase):
    def test_invalid_duration_fails_before_creating_seat(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "sample"
            for seconds in ("0", "-0.25", "nan", "inf", "-inf"):
                with self.subTest(seconds=seconds):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, out, f"--seconds={seconds}"],
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, 2)
                    self.assertIn(
                        "--seconds must be finite and greater than zero", result.stderr
                    )
                    self.assertFalse(out.exists())
