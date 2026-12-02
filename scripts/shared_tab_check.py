"""Check shared CLI tab discovery and background control on a private seat."""

import argparse
from functools import partial
import http.server
import json
from pathlib import Path
import subprocess
import threading
import time

from seat import ROOT, Seat
from links_check import navigate


class RequestHandler(http.server.SimpleHTTPRequestHandler):
    requests = []

    def do_GET(self):
        self.requests.append(self.path)
        super().do_GET()

    def log_message(self, *_args):
        pass


def read_session(path):
    return json.loads(path.read_text())


def cli_command(cli, seat, *args):
    env = dict(seat.env)
    env.pop("BROWSER_CLI_SESSION", None)
    env.pop("BROWSER_CLI_TAB", None)
    return subprocess.run(
        [cli, "--browser", "shared", *args],
        env=env,
        capture_output=True,
        text=True,
        timeout=8,
    )


def check(out):
    root = out / "web"
    root.mkdir(parents=True)
    (root / "decoy.html").write_text(
        """<title>Background decoy</title>
        <label>Identifier<input type=email></label>
        <button id=save onclick="document.querySelector('output').textContent=document.querySelector('input').value">Save</button>
        <output>Waiting</output><p id=key>Waiting for key</p>
        <script>document.addEventListener('keydown', e => { if (e.isTrusted) document.querySelector('#key').textContent=e.key; });</script>"""
    )
    (root / "selected.html").write_text("<title>Selected restored document</title>")
    (root / "private.html").write_text("<title>Private fixture</title>Private fixture")
    RequestHandler.requests = []
    server = http.server.ThreadingHTTPServer(
        ("127.0.0.1", 0), partial(RequestHandler, directory=root)
    )
    threading.Thread(target=server.serve_forever, daemon=True).start()
    origin = f"http://localhost:{server.server_port}"
    session_path = out / "data/browser/session.json"
    session_path.parent.mkdir(parents=True)
    session_path.write_text(
        json.dumps(
            {
                "windows": [
                    {
                        "active_tab": 9,
                        "active_panel": "tabs",
                        "panels": [{"id": "tabs", "active_tab": 9}],
                        "tabs": [
                            {
                                "id": 73,
                                "panel": "tabs",
                                "url": origin + "/decoy.html",
                                "title": "Background decoy",
                            },
                            {
                                "id": 9,
                                "panel": "tabs",
                                "url": origin + "/selected.html",
                                "title": "Selected",
                            },
                        ],
                    }
                ]
            }
        )
    )
    try:
        # Ordinary startup must restore the saved window without sharing a tab.
        with Seat([str(ROOT / "target/release/browser")], out, scale=1) as seat:
            cli = str(Path.home() / ".cargo/bin/browser-cli")
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                rows_result = cli_command(cli, seat, "--json", "tabs", "list")
                if rows_result.returncode == 0:
                    try:
                        rows = json.loads(rows_result.stdout)
                    except json.JSONDecodeError:
                        rows = None
                    if rows and any(
                        row.get("url", "").endswith("/selected.html") for row in rows
                    ):
                        break
                time.sleep(0.2)
            else:
                raise AssertionError(
                    f"Shared tab list did not restore: {rows_result.stdout} {rows_result.stderr}"
                )

            assert len(rows) == 2, f"Expected only the two regular tabs: {rows!r}"
            assert all(
                set(row) == {"id", "title", "url", "selected"} for row in rows
            ), f"Unexpected shared tab row fields: {rows!r}"
            assert all(isinstance(row["id"], str) for row in rows), rows
            decoy = next(row for row in rows if row["url"].endswith("/decoy.html"))
            selected = next(
                row for row in rows if row["url"].endswith("/selected.html")
            )
            assert all(row["selected"] is False for row in rows), rows
            assert rows.index(decoy) == 0, f"Decoy must be tab index 0: {rows!r}"
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                before = read_session(session_path)["windows"][0]["active_tab"]
                active = next((row for row in rows if row["id"] == str(before)), None)
                if active is selected:
                    break
                time.sleep(0.1)
            else:
                raise AssertionError(
                    f"Persisted active tab {before!r} did not identify the selected row: {rows!r}"
                )
            assert "/decoy.html" not in RequestHandler.requests, (
                "The decoy loaded before CLI inspection; it was not an unloaded-tab check"
            )

            bad_id = cli_command(
                cli, seat, "--tab", "invalid-runtime-tab-id", "get", "title"
            )
            assert bad_id.returncode != 0, "An invalid runtime tab ID was accepted"

            switched = cli_command(
                cli, seat, "--session", "fixture", "tabs", "switch", "0"
            )
            assert switched.returncode == 0, f"tabs switch 0 failed: {switched.stderr}"
            assert read_session(session_path)["windows"][0]["active_tab"] == before, (
                "Binding a CLI session changed the browser's active tab"
            )
            marked_rows = json.loads(
                cli_command(
                    cli, seat, "--session", "fixture", "--json", "tabs", "list"
                ).stdout
            )
            marked_decoy = next(
                row for row in marked_rows if row["url"].endswith("/decoy.html")
            )
            assert (
                marked_decoy["selected"] is True
                and sum(row["selected"] is True for row in marked_rows) == 1
            ), marked_rows

            def session_call(*args):
                return cli_command(cli, seat, "--session", "fixture", *args)

            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                title = session_call("get", "title")
                if title.returncode == 0 and "Background decoy" in title.stdout:
                    break
                time.sleep(0.2)
            else:
                raise AssertionError(
                    f"Session index 0 did not bind to the background decoy: "
                    f"{title.stdout} {title.stderr}"
                )
            assert (
                "Save" in session_call("snapshot", "--interactive", "--compact").stdout
            )
            assert (
                session_call(
                    "fill", "input[type=email]", "owner@example.test"
                ).returncode
                == 0
            )
            assert session_call("click", "#save").returncode == 0
            result = session_call("get", "text", "output")
            assert result.returncode == 0 and "owner@example.test" in result.stdout, (
                f"Background page interaction failed: {result.stdout} {result.stderr}"
            )
            assert session_call("press", "Enter").returncode == 0
            key = session_call("get", "text", "#key")
            assert key.returncode == 0 and key.stdout.strip() == "Enter", key
            assert read_session(session_path)["windows"][0]["active_tab"] == before, (
                "Background page interaction changed the browser's active tab"
            )
            seat.key("p", ("ctrl", "shift"))
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline:
                if len(json.loads(seat.run("niri", "msg", "--json", "windows"))) == 2:
                    break
                time.sleep(0.1)
            else:
                raise AssertionError("Private fixture window did not open")
            navigate(seat, origin + "/private.html")
            deadline = time.monotonic() + 8
            while "/private.html" not in RequestHandler.requests:
                assert time.monotonic() < deadline, "Private page failed to load"
                time.sleep(0.1)
            public = json.loads(cli_command(cli, seat, "--json", "tabs", "list").stdout)
            assert {r["id"] for r in public} == {decoy["id"], selected["id"]}, public
            assert all("/private.html" not in r["url"] for r in public), public
            print(
                "PASS private-window exclusion, trusted Enter, ordinary restore, exact shared JSON rows, unloaded-tab discovery, "
                "invalid ID rejection, 0-based background session switching, and "
                "background interaction without changing active tab"
            )
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    check(parser.parse_args().out.resolve())
