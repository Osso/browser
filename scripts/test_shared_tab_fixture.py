import socket
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

import shared_tab_check
from seat import serve_fixtures


class SharedTabFixtureTest(unittest.TestCase):
    @unittest.skipUnless(
        (shared_tab_check.ROOT / "target/release/browser").is_file(),
        "requires the release browser",
    )
    def test_optimized_probe_rejects_unhandled_enter(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = subprocess.run(
                [sys.executable, "-O", __file__, "--unhandled-enter", tmp],
                capture_output=True,
                text=True,
                timeout=90,
                check=False,
            )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Unexpected key: 'Waiting for key'", result.stderr)
        self.assertNotIn("PASS", result.stdout)

    def test_existing_session_survives_setup_failure_and_releases_server(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            session = out / "data/browser/session.json"
            session.parent.mkdir(parents=True)
            session.write_bytes(b"existing session")
            listeners = []
            before = set(threading.enumerate())

            def start(*args, **kwargs):
                server = serve_fixtures(*args, **kwargs)
                self.addCleanup(server.shutdown)
                listeners.append(server.server_address)
                return server

            with (
                patch.object(shared_tab_check, "serve_fixtures", start),
                self.assertRaises(FileExistsError) as caught,
            ):
                shared_tab_check.check(out)
            self.assertEqual(caught.exception.filename, str(session.parent))
            self.assertEqual(session.read_bytes(), b"existing session")
            self.assertFalse(set(threading.enumerate()) - before)
            for address in listeners:
                with socket.socket() as replacement:
                    replacement.bind(address)
                    replacement.listen()


if __name__ == "__main__":
    if sys.argv[1:2] == ["--unhandled-enter"]:

        def serve_without_key_handler(root, **kwargs):
            decoy = root / "decoy.html"
            html, separator, _ = decoy.read_text().partition("<script>")
            if not separator:
                raise ValueError("missing fixture key handler")
            decoy.write_text(html)
            return serve_fixtures(root, **kwargs)

        with patch.object(
            shared_tab_check, "serve_fixtures", serve_without_key_handler
        ):
            shared_tab_check.check(Path(sys.argv[2]))
    else:
        unittest.main()
