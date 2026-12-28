"""WebKit looks for a new version of a service worker after a navigation. The site must get its
cookies with that request, or it can answer with a new session that replaces the sign-in.

Runs in a private seat. Usage: service_worker_cookie_check.py OUT [--binary PATH]
"""

import argparse
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from agent_tab_sleep_check import PREFS
from background_tab_check import Signer, wait_for
from seat import TARGET, Seat
from tab_owner_check import Sessions

PAGE = """<!doctype html><title>Waiting</title><script>
  navigator.serviceWorker.register('/worker.js');
  navigator.serviceWorker.ready.then(() => { document.title = 'Ready'; });
</script>"""
COOKIES = {"plain": "", "lax": "; SameSite=Lax", "strict": "; SameSite=Strict"}


class Site(BaseHTTPRequestHandler):
    worker_requests = []

    def log_message(self, *_):
        pass

    def do_GET(self):
        is_worker = self.path == "/worker.js"
        if is_worker:
            cookies = self.headers.get("cookie", "")
            self.worker_requests.append(sorted(filter(None, cookies.split("; "))))
        body = b"onfetch = () => {}" if is_worker else PAGE.encode()
        self.send_response(200)
        if self.path == "/sign-in":
            for name, rule in COOKIES.items():
                self.send_header("Set-Cookie", f"{name}=1; Path=/; Max-Age=999{rule}")
        self.send_header("Content-Type", "text/javascript" if is_worker else "text/html")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def check(out, binary, renderer):
    out.mkdir(parents=True)
    signer = Signer(out, out / "config")
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(PREFS)
    site = ThreadingHTTPServer(("127.0.0.1", 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    with Seat([str(binary)], out, renderer=renderer, scale=1) as seat:
        sessions = Sessions(seat.runtime / "browser/shared-tab.sock", signer)
        for path in ("sign-in", "next"):
            url = f"http://localhost:{site.server_port}/{path}"
            tab = json.loads(sessions.call("a", "new", 0, url))["id"]
            wait_for(
                # The first page after a cold start can be too slow for one command.
                lambda: sessions.reply("a", "title", tab),
                lambda reply: "Ready" in reply.values(),
                f"{path} has no service worker",
            )
        # The first request registers the worker, and a later one looks for a new version.
        wait_for(
            lambda: Site.worker_requests,
            lambda requests: len(requests) > 1,
            "WebKit did not look for a new version",
        )
    expected = sorted(f"{name}=1" for name in COOKIES)
    for cookies in Site.worker_requests:
        print("worker request with", cookies, flush=True)
    assert all(cookies == expected for cookies in Site.worker_requests), "cookies are missing"
    print("PASS")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    parser.add_argument("--renderer", default="gles2")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve(), args.renderer)


if __name__ == "__main__":
    main()
