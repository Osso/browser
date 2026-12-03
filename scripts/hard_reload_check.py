"""Run: python scripts/hard_reload_check.py FRESH_OUT [--binary PATH]."""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from queue import Queue
from threading import Thread
from urllib.parse import parse_qs, urlsplit

from layout import TAB_LIST_TOP, TAB_PITCH
from seat import Seat, TARGET
from zoom_keys_check import seed_tabs

PAGE = b"""<!doctype html><title>Reload check</title><script src="/version.js"></script>
<script>
const remembered = localStorage.marker || 'empty';
localStorage.marker = 'saved';
fetch('/seen?' + new URLSearchParams({page: location.pathname, version, remembered}));
</script>"""


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        url = urlsplit(self.path)
        cache = "no-store"
        if url.path == "/seen":
            data = parse_qs(url.query)
            self.server.seen.put(
                tuple(data[key][0] for key in ("page", "version", "remembered"))
            )
            body, mime = b"", "text/plain"
        elif url.path == "/version.js":
            print(
                "script GET",
                self.server.version,
                "Cache-Control:",
                self.headers.get("Cache-Control"),
                "If-None-Match:",
                self.headers.get("If-None-Match"),
                flush=True,
            )
            if self.headers.get("If-None-Match") == '"fixture"':
                self.send_response(304)
                self.end_headers()
                return
            body = f"const version = {self.server.version};".encode()
            cache, mime = "public, max-age=86400, immutable", "application/javascript"
        elif url.path in ("/first.html", "/second.html"):
            body, mime = PAGE, "text/html"
        else:
            self.send_error(404)
            return
        self.send_response(200)
        if url.path == "/version.js":
            self.send_header("ETag", '"fixture"')
        self.send_header("Content-Type", mime)
        self.send_header("Cache-Control", cache)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def expect(server, page, version, remembered):
    actual = server.seen.get(timeout=10)
    actual_page, actual_version, actual_memory = actual
    if (actual_page, actual_memory) != (page, remembered) or (
        version is not None and actual_version != str(version)
    ):
        expected_version = "any" if version is None else str(version)
        raise AssertionError(
            f"expected page={page}, version={expected_version}, storage={remembered}; got {actual!r}"
        )
    print("PASS", *actual, flush=True)


@contextmanager
def reload_server():
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.version = 1
        server.seen = Queue()
        worker = Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield server
        finally:
            server.shutdown()
            worker.join()


def check(out, binary):
    with reload_server() as server:
        seed_tabs(out, f"http://127.0.0.1:{server.server_port}")
        with Seat([str(binary)], out, scale=1.0) as seat:
            seat.wait_for_window("browser")
            expect(server, "/second.html", 1, "empty")
            seat.click(160, TAB_LIST_TOP + TAB_PITCH // 2)
            expect(server, "/first.html", 1, "saved")
            seat.click(650, 330)
            server.version = 2
            seat.key("r", ("ctrl",))
            expect(server, "/first.html", 1, "saved")
            for key, mods in [("r", ("ctrl", "shift")), ("F5", ("ctrl",))]:
                seat.key(key, mods)
                expect(server, "/first.html", server.version, "saved")
                server.version += 1
            seat.click(160, TAB_LIST_TOP + TAB_PITCH + TAB_PITCH // 2)
            seat.click(650, 330)
            seat.key("r", ("ctrl",))
            # The first report after switching back must be from this explicit reload.
            expect(server, "/second.html", None, "saved")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve())
