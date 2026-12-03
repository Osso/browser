import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread
from unittest.mock import patch
from urllib.error import HTTPError

import build_browser_tls as tls


class ArchiveRetryTest(unittest.TestCase):
    def serve_archive(self, retry_after):
        requests = []

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                if len(requests) == 1:
                    self.send_response(503)
                    self.send_header("Retry-After", retry_after)
                    self.end_headers()
                else:
                    self.send_response(200)
                    self.end_headers()
                    self.wfile.write(b"archive bytes")

        server = self.enterContext(HTTPServer(("127.0.0.1", 0), Handler))
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        self.addCleanup(worker.join)
        self.addCleanup(server.shutdown)
        self.enterContext(
            patch.object(tls, "URL", f"http://127.0.0.1:{server.server_port}/archive")
        )
        return requests

    def test_elapsed_asctime_date_allows_retry(self):
        requests = self.serve_archive("Sun Nov  6 08:49:37 1994")
        self.assertEqual(tls.download(), b"archive bytes")
        self.assertEqual(requests, ["/archive", "/archive"])

    def test_invalid_retry_after_does_not_abort_transient_retry(self):
        requests = self.serve_archive("soon")
        self.assertEqual(tls.download(), b"archive bytes")
        self.assertEqual(requests, ["/archive", "/archive"])

    def test_underscore_in_seconds_is_not_a_long_retry_delay(self):
        requests = self.serve_archive("1_000")
        self.assertEqual(tls.download(), b"archive bytes")
        self.assertEqual(requests, ["/archive", "/archive"])

    def test_long_decimal_delay_does_not_retry_early(self):
        requests = self.serve_archive("9" * 5000)
        with self.assertRaises(HTTPError) as caught:
            tls.download()
        caught.exception.close()
        self.assertEqual(caught.exception.code, 503)
        self.assertEqual(requests, ["/archive"])

    def test_distant_asctime_date_does_not_retry_early(self):
        requests = self.serve_archive("Fri Jan  1 00:00:00 2100")
        with self.assertRaises(HTTPError) as caught:
            tls.download()
        caught.exception.close()
        self.assertEqual(caught.exception.code, 503)
        self.assertEqual(requests, ["/archive"])
