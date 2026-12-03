import threading
import time
import unittest
from http.client import IncompleteRead
from http.server import BaseHTTPRequestHandler, HTTPServer
from itertools import pairwise

from webdriver_fixture import wait_for_driver, webdriver_request


class DriverReadinessTest(unittest.TestCase):
    def serve(self, handler):
        server = self.enterContext(HTTPServer(("127.0.0.1", 0), handler))
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        self.addCleanup(worker.join)
        self.addCleanup(server.shutdown)
        return f"http://127.0.0.1:{server.server_port}"

    def test_only_readiness_polling_retries_an_incomplete_reply(self):
        requests = []

        class Interrupted(BaseHTTPRequestHandler):
            def reply(self):
                requests.append((self.command, self.path))
                body = b'{"value":{"ready":true}}'
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body if len(requests) == 2 else body[:10])

            do_GET = do_POST = reply

        base = self.serve(Interrupted)
        wait_for_driver(base)
        with self.assertRaises(IncompleteRead):
            webdriver_request(base, "/session", "POST", {})
        self.assertEqual(
            requests, [("GET", "/status"), ("GET", "/status"), ("POST", "/session")]
        )

    def test_busy_driver_gets_time_between_status_requests(self):
        arrivals = []

        class Status(BaseHTTPRequestHandler):
            def do_GET(self):
                arrivals.append(time.monotonic())
                self.send_response(200)
                self.end_headers()
                self.wfile.write(
                    b'{"value":{"ready":true}}'
                    if len(arrivals) >= 3
                    else b'{"value":{"ready":false}}'
                )

        wait_for_driver(self.serve(Status))
        self.assertEqual(len(arrivals), 3)
        for earlier, later in pairwise(arrivals):
            self.assertGreaterEqual(later - earlier, 0.09)
