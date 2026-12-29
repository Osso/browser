"""Check which answer the keys give to a page's confirm dialog, in a private seat.

Run from scripts/: python3 -B script_dialog_check.py OUT [--binary PATH]
"""

import argparse
import queue
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from layout import ROOT
from seat import Seat
from theme_check import PAGE_MIDDLE, wait_text

PAGE = (
    "<body style='background:#fff;height:100vh'"
    " onclick=\"fetch('/answer/' + confirm('Question'))\">Ready"
)
CASES = {
    "enter": (["Return"], "true"),
    "tab-to-cancel": (["Tab", "Return"], "false"),
    "tab-to-ok": (["Tab", "Tab", "Return"], "true"),
    "escape": (["Escape"], "false"),
}
answers = queue.Queue()


class Website(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/answer/"):
            answers.put(self.path.removeprefix("/answer/"))
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(PAGE.encode())

    def log_message(self, *_):
        pass


def answer_with(seat, name, keys):
    seat.click(*PAGE_MIDDLE)
    wait_text(seat, "Question")
    for index, key in enumerate(keys):
        seat.key(key)
        time.sleep(0.5)
        seat.screenshot(f"{name}-{index}")
    try:
        return answers.get(timeout=5)
    except queue.Empty:
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Website)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    failed = 0
    with Seat([str(args.binary.resolve())], out, env={"HOME": str(out)}) as seat:
        time.sleep(8)
        seat.navigate(f"http://127.0.0.1:{server.server_port}/")
        wait_text(seat, "Ready", timeout=45)
        for name, (keys, expected) in CASES.items():
            answer = answer_with(seat, name, keys)
            passed = answer == expected
            failed += not passed
            print(f"{'PASS' if passed else 'FAIL'} {name}: {answer}, expected {expected}", flush=True)
            if answer is None:
                break
    raise SystemExit(bool(failed))


if __name__ == "__main__":
    main()
