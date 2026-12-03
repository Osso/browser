import json
import tempfile
import unittest
from pathlib import Path

from mouse_check import run_case
from seat import TARGET


@unittest.skipUnless((TARGET / "release/browser").is_file(), "release browser required")
class MouseCaseTest(unittest.TestCase):
    def test_failure_survives_a_later_pass_and_preserves_screenshots(self):
        def inspect_window(check, checks):
            for name, expected in [
                ("missing-window", "not-the-browser"),
                ("open-window", "browser"),
            ]:
                checks.check(
                    check.seat,
                    name,
                    lambda _: (bool(check.seat.window_ids(expected)), expected),
                    timeout=0,
                )

        with tempfile.TemporaryDirectory(dir=TARGET) as directory:
            out = Path(directory).resolve()
            with self.assertRaisesRegex(
                AssertionError, "failed checks: missing-window;"
            ):
                run_case(
                    (TARGET / "release/browser").resolve(), out, "", inspect_window
                )
            results = json.loads((out / "observations.json").read_bytes())
            self.assertEqual(
                [(r["step"], r["ok"]) for r in results],
                [("missing-window", False), ("open-window", True)],
            )
            for result in results:
                self.assertTrue(Path(result["screenshot"]).is_file())
