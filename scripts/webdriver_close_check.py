"""Run: python scripts/webdriver_close_check.py (release browser, private seat)."""

from pathlib import Path
import socket
from tempfile import TemporaryDirectory
import unittest

from webdriver_fixture import wait_for_driver, webdriver_request
from seat import ROOT, Seat

BROWSER = ROOT / "target/release/browser"
DRIVER = Path("/usr/bin/WPEWebDriver")


class WebDriverCloseTest(unittest.TestCase):
    def test_multi_view_teardown(self):
        with socket.socket() as reserve:
            reserve.bind(("127.0.0.1", 0))
            port = reserve.getsockname()[1]
        base = f"http://127.0.0.1:{port}"

        def request(path, method="GET", body=None):
            status, value = webdriver_request(base, path, method, body)
            self.assertEqual(status, 200, (method, path, value))
            return value

        with (
            TemporaryDirectory(dir=ROOT / "target") as out,
            Seat(
                [str(DRIVER), "--host=127.0.0.1", f"--port={port}"], Path(out), scale=1
            ) as seat,
        ):
            wait_for_driver(base)
            caps = {
                "browserName": "Browser",
                "wpe:browserOptions": {
                    "binary": str(BROWSER),
                    "args": ["--automation"],
                },
            }
            session = (
                "/session/"
                + request("/session", "POST", {"capabilities": {"alwaysMatch": caps}})[
                    "sessionId"
                ]
            )
            seat.wait_for_window("browser")
            handles = request(session + "/window/handles")
            self.assertEqual(len(handles), 1)
            for _ in range(8):
                handle = request(session + "/window/new", "POST", {"type": "tab"})[
                    "handle"
                ]
                self.assertNotIn(handle, handles)
                handles.append(handle)
            for _ in range(5):
                request(session + "/window", "POST", {"handle": handles.pop()})
                self.assertCountEqual(request(session + "/window", "DELETE"), handles)
            self.assertIsNone(request(session, "DELETE"))
            status, error = webdriver_request(base, session + "/window/handles")
            self.assertEqual((status, error["error"]), (404, "invalid session id"))


if __name__ == "__main__":
    unittest.main()
