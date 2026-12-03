"""Test installed browser-cli against the release browser in a private Wayland seat."""

import argparse
import http.server
import json
import os
import socket
import threading
from pathlib import Path

from seat import ROOT, Seat
from webdriver_fixture import wait_for_driver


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


def require_value(actual, expected, command):
    if actual != expected:
        raise AssertionError(f"{command}: expected {expected!r}, got {actual!r}")


def require_save_button(snapshot):
    # The CLI prints a description on the first line, then the JSON control list.
    controls = json.loads(snapshot.partition("\n")[2])
    if not isinstance(controls, list) or not any(
        isinstance(control, dict)
        and control.get("tag") == "button"
        and control.get("label") == "Save"
        for control in controls
    ):
        raise AssertionError(f"snapshot: missing Save button: {snapshot!r}")


def check(out):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        with socket.socket() as reserve:
            reserve.bind(("127.0.0.1", 0))
            port = reserve.getsockname()[1]
        url = f"http://localhost:{server.server_port}/"
        binary = ROOT / "target/release/browser"
        cli = str(Path.home() / ".cargo/bin/browser-cli")
        env = {"BROWSER_CLI_WPE_BINARY": str(binary)}
        with Seat(
            ["/usr/bin/WPEWebDriver", "--host=127.0.0.1", f"--port={port}"],
            out,
            env=env,
            scale=1,
        ) as seat:
            wait_for_driver(f"http://127.0.0.1:{port}")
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
            require_value(call("get", "url"), url, "get url")
            require_value(call("get", "title"), "WPE CLI fixture", "get title")
            windows = json.loads(seat.run("niri", "msg", "--json", "windows"))
            if not any(
                window["app_id"] == "browser"
                and os.path.samefile(f"/proc/{window['pid']}/exe", binary)
                for window in windows
            ):
                raise AssertionError(f"no browser window for {binary}: {windows!r}")
            require_save_button(call("snapshot", "--interactive", "--compact"))
            call("fill", "#name", "private-seat")
            call("click", "button")
            require_value(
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
