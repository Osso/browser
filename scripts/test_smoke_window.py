import json
import os
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch

from seat import Seat, TARGET
from sidebar_check import run_case
from smoke import check_browser_window, main


class SmokeWindowTest(unittest.TestCase):
    def test_fixture_worker_stops_when_seat_cannot_open_log(self):
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "app.log"
            log.mkdir()
            before = set(threading.enumerate())
            with patch.object(
                sys, "argv", ["smoke.py", directory, "--binary", sys.executable]
            ):
                with self.assertRaises(IsADirectoryError) as error:
                    main()
            self.assertEqual(Path(error.exception.filename), log)
            for worker in set(threading.enumerate()) - before:
                worker.join(timeout=1)
                self.assertFalse(worker.is_alive(), worker.name)

    def test_path_only_binary_is_inspected_after_the_seat_exits(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "smoke-path-only").symlink_to("/usr/bin/true")
            out = root / "run"
            with (
                patch.dict(
                    os.environ, {"PATH": directory + os.pathsep + os.environ["PATH"]}
                ),
                patch.object(
                    sys, "argv", ["smoke.py", str(out), "--binary", "smoke-path-only"]
                ),
                patch("smoke.run", return_value=[]),
                self.assertRaises(SystemExit),
            ):
                main()
            results = {
                item["step"]: item
                for item in json.loads((out / "results.json").read_bytes())
            }
            self.assertFalse(results["browser window still open at the end"]["ok"])
            linkage = results["binary links no GTK"]
            self.assertTrue(linkage["ok"], linkage["seen"])

    @unittest.skipUnless(
        (TARGET / "release/browser").is_file(), "release browser required"
    )
    def test_sidebar_case_cannot_pass_after_its_browser_window_closes(self):
        def close_browser(check):
            check.seat.run("niri", "msg", "action", "close-window")
            check.seat.wait_for_app_exit()
            self.assertTrue(check.seat.alive())

        with tempfile.TemporaryDirectory() as directory:
            result = run_case(
                close_browser,
                str((TARGET / "release/browser").resolve()),
                "",
                Path(directory) / "run",
            )
            self.assertFalse(result["ok"])
            self.assertEqual(
                result["error"], "no browser window at the end of the case"
            )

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
