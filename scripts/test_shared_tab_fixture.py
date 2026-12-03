import socket
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

import shared_tab_check
from seat import serve_fixtures


class SharedTabFixtureTest(unittest.TestCase):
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
