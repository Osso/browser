import socket
import tempfile
import threading
import tracemalloc
import unittest
from contextlib import closing
from http.client import HTTPConnection
from pathlib import Path
from unittest.mock import patch

from seat import FixtureServer, serve_fixtures


class FixtureRangeTest(unittest.TestCase):
    def setUp(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.directory = directory
        (directory / "sample").write_bytes(b"0123456789")
        self.server = self.enterContext(serve_fixtures(directory))

    def test_context_exit_stops_worker_when_probe_raises(self):
        before = set(threading.enumerate())
        with self.assertRaisesRegex(RuntimeError, "probe failed"):
            with serve_fixtures(self.directory) as server:
                self.addCleanup(server.shutdown)
                (worker,) = set(threading.enumerate()) - before
                raise RuntimeError("probe failed")
        worker.join(timeout=1)
        self.assertFalse(worker.is_alive(), "fixture worker survived context exit")

    def test_worker_start_failure_releases_the_listening_port(self):
        server = FixtureServer(("127.0.0.1", 0), self.server.RequestHandlerClass)
        self.addCleanup(server.server_close)
        address = server.server_address
        with (
            patch("seat.FixtureServer", return_value=server),
            patch.object(
                threading.Thread,
                "start",
                side_effect=RuntimeError("worker unavailable"),
            ),
            self.assertRaisesRegex(RuntimeError, "worker unavailable"),
        ):
            serve_fixtures(self.directory)
        with socket.socket() as replacement:
            replacement.bind(address)
            replacement.listen()

    def test_shutdown_releases_the_listening_port(self):
        address = self.server.server_address
        self.server.shutdown()
        with socket.socket() as replacement:
            replacement.bind(address)
            replacement.listen()

    def test_large_partial_response_has_bounded_memory(self):
        size = 16 * 1024 * 1024
        with (self.directory / "clip").open("wb") as clip:
            clip.truncate(size)
        with closing(
            HTTPConnection("127.0.0.1", self.server.server_port, timeout=5)
        ) as conn:
            tracemalloc.start()
            try:
                conn.request("GET", "/clip", headers={"Range": f"bytes=1-{size - 2}"})
                response = conn.getresponse()
                self.assertEqual(response.status, 206)
                received = 0
                while chunk := response.read(65536):
                    received += len(chunk)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
        self.assertEqual(received, size - 2)
        self.assertLess(peak, 4 * 1024 * 1024)

    def test_media_responses(self):
        for spec, status, content_range, body in [
            ("bytes=-3", 206, "bytes 7-9/10", b"789"),
            ("bytes=-15", 206, "bytes 0-9/10", b"0123456789"),
            ("bytes=2-5", 206, "bytes 2-5/10", b"2345"),
            ("bytes=8-", 206, "bytes 8-9/10", b"89"),
            ("bytes=10-", 416, "bytes */10", b""),
            ("bytes=-0", 416, "bytes */10", b""),
            ("bytes=-", 200, None, b"0123456789"),
            (f"bytes={'0' * 40}2-{'0' * 40}5", 206, "bytes 2-5/10", b"2345"),
            (f"bytes=-{'0' * 40}3", 206, "bytes 7-9/10", b"789"),
            (f"bytes={'9' * 5000}-", 416, "bytes */10", b""),
            (f"bytes=8-{'9' * 5000}", 206, "bytes 8-9/10", b"89"),
            (f"bytes=-{'9' * 5000}", 206, "bytes 0-9/10", b"0123456789"),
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
