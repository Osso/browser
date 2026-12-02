import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("window_drag_check.py")


class WindowDragCliTest(unittest.TestCase):
    def test_unknown_cases_fail_before_any_selected_case_runs(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "proof"
            for cases in [("outside-cpoy",), ("outside-copy", "outside-cpoy")]:
                with self.subTest(cases=cases):
                    result = subprocess.run(
                        [sys.executable, SCRIPT, out, *cases],
                        capture_output=True,
                        text=True,
                        timeout=5,
                    )
                    self.assertEqual(result.returncode, 2)
                    self.assertIn("invalid choice: 'outside-cpoy'", result.stderr)
                    self.assertIn("outside-copy", result.stderr)
                    self.assertFalse(out.exists())
