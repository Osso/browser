import sys
import tempfile
import time
import unittest
from pathlib import Path

from seat import Seat
from smoke import check_browser_window


class SmokeWindowTest(unittest.TestCase):
    def test_live_compositor_without_the_app_cannot_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            with Seat(
                [sys.executable, "-c", "raise SystemExit(17)"],
                out,
                scale=1,
                renderer="pixman",
            ) as seat:
                deadline = time.monotonic() + 5
                while (
                    "app exit status 17"
                    not in (out / "app.log").read_text().splitlines()
                ):
                    self.assertLess(
                        time.monotonic(), deadline, "test application did not exit"
                    )
                    time.sleep(0.05)
                self.assertTrue(seat.alive())
                result = check_browser_window(seat)
                self.assertFalse(result["ok"])
                self.assertEqual(result["seen"], "no browser window")
