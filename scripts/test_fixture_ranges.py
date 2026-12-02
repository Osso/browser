import tempfile
import unittest
from contextlib import closing
from http.client import HTTPConnection
from pathlib import Path

from seat import serve_fixtures


class FixtureRangeTest(unittest.TestCase):
    def setUp(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (directory / "sample").write_bytes(b"0123456789")
        self.server = self.enterContext(serve_fixtures(directory))
        self.addCleanup(self.server.shutdown)

    def test_media_responses(self):
        for spec, status, content_range, body in [
            ("bytes=-3", 206, "bytes 7-9/10", b"789"),
            ("bytes=-15", 206, "bytes 0-9/10", b"0123456789"),
            ("bytes=2-5", 206, "bytes 2-5/10", b"2345"),
            ("bytes=8-", 206, "bytes 8-9/10", b"89"),
            ("bytes=10-", 416, "bytes */10", b""),
            ("bytes=-0", 416, "bytes */10", b""),
            ("bytes=-", 200, None, b"0123456789"),
        ]:
            with self.subTest(spec=spec):
                with closing(
                    HTTPConnection("127.0.0.1", self.server.server_port, timeout=3)
                ) as conn:
                    conn.request("GET", "/sample", headers={"Range": spec})
                    response = conn.getresponse()
                    self.assertEqual(response.status, status)
                    self.assertEqual(response.getheader("Content-Range"), content_range)
                    self.assertEqual(
                        response.getheader("Content-Length"), str(len(body))
                    )
                    self.assertEqual(response.read(), body)
