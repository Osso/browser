"""Check that Tab moves through the elements of the page, with real keys in a private seat.

Run: python scripts/page_tab_check.py OUT [--binary PATH]
Build the browser and scripts/vpointer example first.
"""

import argparse
import queue
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread

from seat import TARGET, Seat

PAGE = b"""<!doctype html><meta charset=utf-8><title>tab</title>
<input id=first><a id=second href=/x>link</a><button id=third>button</button>
<script>
addEventListener("focusin", (event) => fetch("/focus/" + event.target.id, { method: "POST" }));
onload = () => fetch("/focus/ready", { method: "POST" });
</script>"""


def serve(reports):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(PAGE)

        def do_POST(self):
            reports.put(self.path.rsplit("/", 1)[1])
            self.send_response(204)
            self.end_headers()

        def log_message(self, *_):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    Thread(target=server.serve_forever, daemon=True).start()
    return server


def expect(reports, name):
    """The focus must reach the element; a Tab that the browser takes sends nothing."""
    try:
        found = reports.get(timeout=20 if name == "ready" else 5)
    except queue.Empty:
        raise AssertionError(f"the page did not report {name!r}") from None
    assert found == name, f"the focus went to {found!r}, not to {name!r}"
    print(f"PASS {name}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    options = parser.parse_args()
    reports = queue.Queue()
    server = serve(reports)
    with Seat([str(options.binary.resolve())], options.out, scale=1.0) as seat:
        seat.wait_for_window("browser")
        seat.navigate(f"http://127.0.0.1:{server.server_port}/")
        expect(reports, "ready")
        for name in ("first", "second", "third"):
            seat.key("Tab")
            expect(reports, name)
        for name in ("second", "first"):
            seat.key("Tab", ("shift",))
            expect(reports, name)
        seat.key("Tab", ("ctrl", "shift"))
        assert reports.empty(), "Ctrl+Shift+Tab moved the focus in the page"
    print("PASS Tab and Shift+Tab move through the page")


if __name__ == "__main__":
    main()
