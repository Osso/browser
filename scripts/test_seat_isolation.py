import json
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from seat import Seat


class CompositorIsolationTest(unittest.TestCase):
    def setUp(self):
        self.out = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(
            patch.dict(os.environ, {"NIRI_SOCKET": str(self.out / "parent.sock")})
        )

    def test_cage_only_has_no_niri_endpoint(self):
        with Seat(["sleep", "30"], self.out, renderer="pixman") as seat:
            inherited = seat.run(
                sys.executable,
                "-c",
                "import os; print(os.getenv('NIRI_SOCKET', 'unset'))",
            )
            self.assertEqual(inherited.strip(), "unset")
            with self.assertRaisesRegex(RuntimeError, "requires nested niri"):
                seat.wait_for_window("browser")

    def test_nested_app_logs_to_literal_output_directory(self):
        out = self.out / "run $1"
        app = [
            sys.executable,
            "-c",
            "import sys; print(sys.argv[1]); sys.exit(17)",
            "argument with spaces",
        ]
        with Seat(app, out, renderer="pixman", scale=1):
            deadline = time.monotonic() + 5
            while True:
                lines = (out / "app.log").read_text(errors="replace").splitlines()
                if "app exit status 17" in lines or time.monotonic() >= deadline:
                    break
                time.sleep(0.1)
            self.assertIn("argument with spaces", lines)
            self.assertIn("app exit status 17", lines)

    def test_nested_seat_uses_its_private_niri(self):
        with Seat(["sleep", "30"], self.out, renderer="pixman", scale=1) as seat:
            endpoint = Path(seat.run("printenv", "NIRI_SOCKET").strip())
            self.assertEqual(endpoint.parent, seat.runtime)
            self.assertTrue(endpoint.is_socket())
            self.assertTrue(json.loads(seat.run("niri", "msg", "--json", "outputs")))
