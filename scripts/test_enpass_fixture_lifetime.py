import socket
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

import enpass_check
from logins_check import picker_command
from seat import serve_fixtures


class FixtureLifetimeTest(unittest.TestCase):
    def test_installed_picker_uses_selected_browser_and_engine(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            out = root / "seat"
            tree = root / "live"
            binary = tree / "bin/browser"
            binary.parent.mkdir(parents=True)
            binary.touch()
            lib = tree / "halcyon/lib"
            with self.assertRaisesRegex(FileNotFoundError, "Halcyon"):
                picker_command(out, binary)
            lib.mkdir(parents=True)
            (lib / "libWPEWebKit-2.0.so.1").touch()
            self.assertEqual(
                picker_command(out, binary),
                ["env", f"LD_LIBRARY_PATH={lib}", str(binary)],
            )
            entry = (out / "data/applications/browser.desktop").read_text()
            self.assertIn(f"Exec={binary} %u", entry.splitlines())

    def test_setup_failure_leaves_no_listener_or_worker(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            out = root / "out"
            for missing in (True, False):
                if not missing:
                    (root / "fixture.json").write_text('{"credential_id":"example"}')
                addresses = []
                workers = []

                def start_server(**kwargs):
                    if len(addresses) == 2:
                        raise OSError("fixture port unavailable")
                    before = set(threading.enumerate())
                    server = serve_fixtures(**kwargs)
                    self.addCleanup(server.shutdown)
                    addresses.append(server.server_address)
                    workers.extend(set(threading.enumerate()) - before)
                    return server

                with (
                    self.subTest(missing=missing),
                    patch.object(sys, "argv", ["enpass_check", str(out)]),
                    patch.object(enpass_check, "RP", root),
                    patch.object(enpass_check.subprocess, "run"),
                    patch.object(enpass_check, "serve_fixtures", start_server),
                ):
                    with self.assertRaisesRegex(
                        OSError, "fixture.json" if missing else "port unavailable"
                    ):
                        enpass_check.main()
                    self.assertEqual(len(addresses), 0 if missing else 2)
                    for worker in workers:
                        worker.join(timeout=1)
                        self.assertFalse(worker.is_alive())
                    for address in addresses:
                        with socket.socket() as replacement:
                            replacement.bind(address)
