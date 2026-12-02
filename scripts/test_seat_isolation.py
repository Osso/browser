import json
import os
import sys
import tempfile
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

    def test_nested_seat_uses_its_private_niri(self):
        with Seat(["sleep", "30"], self.out, renderer="pixman", scale=1) as seat:
            endpoint = Path(seat.run("printenv", "NIRI_SOCKET").strip())
            self.assertEqual(endpoint.parent, seat.runtime)
            self.assertTrue(endpoint.is_socket())
            self.assertTrue(json.loads(seat.run("niri", "msg", "--json", "outputs")))
