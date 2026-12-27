"""Verify that a site has the same data after a restart and after a crash, in a private seat.

From scripts/: python site_data_check.py OUT [--binary BROWSER] [--engine HALCYON]
HALCYON is mounted over the installed engine for the browser under test only.
"""

import argparse
import json
import os
import signal
import time
from contextlib import contextmanager, suppress
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from queue import Queue
from threading import Thread
from urllib.parse import parse_qs, urlsplit

from containers_check import CONFIG
from print_check import INSTALLED_ENGINE
from seat import Seat
from session_check import kill_browser, profile_env
from sidebar_check import require

ROOT = Path(__file__).resolve().parent.parent
PREFS = "[sidebar]\nhide_empty_panels = false\n[shortcuts]\nunload_tabs = \"alt-shift-u\"\n"
YEAR = 365 * 24 * 60 * 60
SAVE_TIME = 2  # A stop or a crash loses only the last moment.
PRIVATE = "only-in-a-private-window"
SIGN_IN = """<!DOCTYPE html><script>
    const value = new URLSearchParams(location.search).get("value");
    localStorage.setItem("basket", value);
    sessionStorage.setItem("step", value);
    location.replace("/page");
</script>"""
PAGE = """<!DOCTYPE html><title>Shop</title><script>
    const { basket } = localStorage, { step } = sessionStorage;
    fetch("/report", { method: "POST", body: JSON.stringify({ cookies: document.cookie, basket, step }) });
</script>"""


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        url = urlsplit(self.path)
        pages = {"/sign-in": SIGN_IN, "/sign-out": PAGE, "/page": PAGE}
        if url.path not in pages:
            self.send_error(404)
            return
        self.send_response(200)
        for cookie in self.cookies(url):
            self.send_header("Set-Cookie", cookie)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(pages[url.path].encode())

    @staticmethod
    def cookies(url):
        if url.path == "/sign-out":
            return ["dropped=; Path=/; Max-Age=0"]
        if url.path != "/sign-in":
            return []
        value = parse_qs(url.query)["value"][0]
        return [f"login={value}; Path=/; HttpOnly; SameSite=Lax", f"dropped={value}; Path=/",
                f"visitor={value}; Path=/; Max-Age={YEAR}"]

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        sent = {name: cookie.value for name, cookie in SimpleCookie(self.headers["Cookie"]).items()}
        readable = SimpleCookie(body.pop("cookies"))
        self.server.reports.put({**body, "sent": sent, "readable": sorted(readable)})
        self.send_response(204)
        self.end_headers()

    def log_message(self, *_):
        return


@contextmanager
def shop():
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.reports = Queue()
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            yield server
        finally:
            server.shutdown()


def signed_in(value, **cookies):
    sent = {"login": value, "visitor": value, **cookies}
    return {"basket": value, "step": value, "sent": sent, "readable": sorted(set(sent) - {"login"})}


def process_tree(root):
    """Returns the process and its descendants, each parent before its children."""
    tree = [root]
    for pid in tree:
        for children in Path(f"/proc/{pid}/task").glob("*/children"):
            tree += map(int, children.read_text().split())
    require(len(tree) > 1, "Browser has no engine processes")
    return tree


def terminate_browser(private):
    """Stops all processes of Browser at the same time, as systemd does. The children go first."""
    (browser,) = {window["pid"] for window in json.loads(private.run("niri", "msg", "--json", "windows"))
                  if window["app_id"] == "browser"}
    for pid in reversed(process_tree(browser)):
        with suppress(ProcessLookupError):
            os.kill(pid, signal.SIGTERM)
    private.wait_for_app_exit()


class Restarts:
    """Starts the same profile again and again, and reads what the shop receives."""

    def __init__(self, binary, engine, out, host):
        self.command = ["bwrap", "--dev-bind", "/", "/", "--bind", str(engine.resolve()),
                        str(INSTALLED_ENGINE), str(binary.resolve())]
        self.out, self.host = out, host
        self.profile = out / "profile"
        config = self.profile / "config/browser"
        config.mkdir(parents=True)
        (config / "containers.toml").write_text(CONFIG)
        (config / "prefs.toml").write_text(PREFS)

    def environment(self):
        return {**profile_env(self.profile), "LD_LIBRARY_PATH": str(INSTALLED_ENGINE / "lib")}

    @contextmanager
    def browser(self, name):
        with Seat(self.command, self.out / name, env=self.environment(), scale=1) as private:
            private.wait_for_window("browser")
            yield private

    def visit(self, private, server, path, expected):
        private.navigate(f"http://{self.host}:{server.server_port}{path}")
        self.expect(server, path, expected)

    def expect(self, server, label, expected):
        report = server.reports.get(timeout=15)
        require(report == expected, f"{self.host} {label}: expected {expected}, got {report}")
        print(f"PASS {self.host} {label}", flush=True)

    def run(self):
        with shop() as server:
            with self.browser("1-sign-in") as private:
                self.visit(private, server, "/sign-in?value=one", signed_in("one", dropped="one"))
                self.visit(private, server, "/sign-out", signed_in("one"))
                time.sleep(SAVE_TIME)
                terminate_browser(private)
            with self.browser("2-after-stop") as private:
                self.expect(server, "after a stop", signed_in("one"))
                self.visit(private, server, "/sign-in?value=two", signed_in("two", dropped="two"))
                self.visit(private, server, "/sign-out", signed_in("two"))
                time.sleep(SAVE_TIME)
                kill_browser(private)
            with self.browser("3-after-crash") as private:
                self.expect(server, "after a crash", signed_in("two"))
                self.visit_privately(private, server)
                terminate_browser(private)
            self.expect_no_private_data()
            with self.browser("4-after-private") as private:
                self.expect(server, "after a private window", signed_in("two"))
                self.leave_and_return(private, server)

    def leave_and_return(self, private, server):
        private.key("t", ("ctrl",))  # Another tab keeps the window open and becomes active.
        time.sleep(1)
        private.key("Tab", ("ctrl", "shift"))
        time.sleep(1)
        private.key("u", ("alt", "shift"))
        time.sleep(1)
        log = (private.out / "app.log").read_text()
        require("unloaded: retired WebKit view" in log, "the tab does not sleep")
        private.key("Tab", ("ctrl", "shift"))
        self.expect(server, "after sleep", signed_in("two"))
        private.key("w", ("ctrl",))
        time.sleep(1)
        private.key("t", ("ctrl", "shift"))
        self.expect(server, "after the tab opens again", signed_in("two"))

    def visit_privately(self, private, server):
        private.key("p", ("ctrl", "shift"))
        time.sleep(2)
        self.visit(private, server, f"/sign-in?value={PRIVATE}", signed_in(PRIVATE, dropped=PRIVATE))
        time.sleep(1)

    def expect_no_private_data(self):
        files = (path for path in self.profile.rglob("*") if path.is_file())
        found = [str(path) for path in files if PRIVATE.encode() in path.read_bytes()]
        require(not found, f"private data on disk: {found}")
        saved = list(self.profile.rglob("session-cookies.json"))
        require(saved, "no saved session cookies")
        closed = [(path, 0o600) for path in saved] + [(self.profile / kind / "browser", 0o700)
                                                      for kind in ("data", "cache")]
        for path, mode in closed:
            require(path.stat().st_mode & 0o777 == mode, f"other users can read {path}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    parser.add_argument("--binary", type=Path, default=target / "debug/browser")
    parser.add_argument("--engine", type=Path, default=INSTALLED_ENGINE)
    args = parser.parse_args()
    # The first host has no container; the second belongs to one.
    for name, host in (("no-container", "127.0.0.1"), ("container", "localhost")):
        Restarts(args.binary, args.engine, args.out.resolve() / name, host).run()


if __name__ == "__main__":
    main()
