from http.server import BaseHTTPRequestHandler, HTTPServer
import threading
import time
import unittest

from webdriver_fixture import wait_for_driver


class DriverReadinessTest(unittest.TestCase):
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

        with HTTPServer(("127.0.0.1", 0), Status) as server:
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                wait_for_driver(f"http://127.0.0.1:{server.server_port}")
            finally:
                server.shutdown()
                worker.join()
        self.assertEqual(len(arrivals), 3)
        for earlier, later in zip(arrivals, arrivals[1:]):
            self.assertGreaterEqual(later - earlier, 0.09)
