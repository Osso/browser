"""Test installed browser-cli against the release browser in a private Wayland seat."""

import argparse
import http.server
import json
import os
from pathlib import Path
import socket
import threading
import time
from urllib.request import urlopen

from seat import ROOT, Seat


class Fixture(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b"""<!doctype html><title>WPE CLI fixture</title><label>Nickname <input id="name"></label>
        <button onclick="document.querySelector('output').textContent=document.querySelector('input').value">Save</button><output>Waiting</output>"""
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def require_text(actual, expected, command):
    if expected not in actual:
        raise AssertionError(f"{command}: expected {expected!r}, got {actual!r}")


def check(out):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        port = reserve.getsockname()[1]
    url = f"http://localhost:{server.server_port}/"
    binary = ROOT / "target/release/browser"
    cli = str(Path.home() / ".cargo/bin/browser-cli")
    env = {"BROWSER_CLI_WPE_BINARY": str(binary)}
    try:
        with Seat(
            ["/usr/bin/WPEWebDriver", "--host=127.0.0.1", f"--port={port}"],
            out,
            env=env,
            scale=1,
        ) as seat:
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                try:
                    with urlopen(
                        f"http://127.0.0.1:{port}/status", timeout=1
                    ) as response:
                        if json.load(response)["value"]["ready"]:
                            break
                except OSError:
                    time.sleep(0.1)
            else:
                raise RuntimeError("private WPEWebDriver did not become ready")
            command = [
                cli,
                "--browser",
                "wpe",
                "--port",
                str(port),
                "--session",
                "acceptance",
            ]

            def call(*args):
                return seat.run(*command, *args).strip()

            call("open", url)
            call("wait", "#name")
            require_text(call("get", "url"), url, "get url")
            require_text(call("get", "title"), "WPE CLI fixture", "get title")
            windows = json.loads(seat.run("niri", "msg", "--json", "windows"))
            if not any(
                window["app_id"] == "browser"
                and os.path.samefile(f"/proc/{window['pid']}/exe", binary)
                for window in windows
            ):
                raise AssertionError(f"no browser window for {binary}: {windows!r}")
            require_text(
                call("snapshot", "--interactive", "--compact"), "Save", "snapshot"
            )
            call("fill", "#name", "private-seat")
            call("click", "button")
            require_text(
                call("get", "text", "output"), "private-seat", "get text output"
            )
            call("close")
            print(
                "PASS: installed CLI navigated, inspected and interacted with the canonical release browser."
            )
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    check(parser.parse_args().out.resolve())
