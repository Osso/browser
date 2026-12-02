"""Check the installed CLI against one restored tab, never the user's compositor."""

import argparse
from functools import partial
import http.server
import json
from pathlib import Path
import subprocess
import threading
import time

from seat import ROOT, Seat


def check(out):
    root = out / "web"
    root.mkdir(parents=True)
    (root / "one.html").write_text("<title>Unshared decoy</title>")
    (root / "selected.html").write_text("""<title>Selected restored document</title>
        <label>Identifier<input type=email></label><button id=save onclick="document.querySelector('output').textContent=document.querySelector('input').value">Save</button><output>Waiting</output>""")
    server = http.server.ThreadingHTTPServer(
        ("127.0.0.1", 0), partial(http.server.SimpleHTTPRequestHandler, directory=root)
    )
    threading.Thread(target=server.serve_forever, daemon=True).start()
    origin = f"http://localhost:{server.server_port}"
    # These saved IDs intentionally differ from the newly allocated runtime IDs.
    session = out / "data/browser/session.json"
    session.parent.mkdir(parents=True)
    session.write_text(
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
                                "url": origin + "/one.html",
                                "title": "Decoy",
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
        with Seat(
            [str(ROOT / "target/release/browser"), "--share-tab", "9", origin],
            out,
            scale=1,
        ) as seat:
            cli = str(Path.home() / ".cargo/bin/browser-cli")

            def call(tab, *args):
                return subprocess.run(
                    [cli, "--browser", "shared", "--tab", str(tab), *args],
                    env=seat.env,
                    capture_output=True,
                    text=True,
                    timeout=8,
                )

            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                title = call(9, "get", "title")
                if (
                    title.returncode == 0
                    and "Selected restored document" in title.stdout
                ):
                    break
                time.sleep(0.2)
            else:
                raise AssertionError(
                    f"Shared tab did not restore: {title.stdout} {title.stderr}"
                )
            for tab in (0, 1, 73):
                assert call(tab, "get", "title").returncode != 0, tab
            assert "Save" in call(9, "snapshot", "--interactive", "--compact").stdout
            assert (
                call(9, "fill", "input[type=email]", "owner@example.test").returncode
                == 0
            )
            assert call(9, "click", "#save").returncode == 0
            assert "owner@example.test" in call(9, "get", "text", "output").stdout
            assert call(9, "open", "https://example.org/").returncode != 0
            assert (
                call(9, "fill", "input[type=password]", "not-a-secret").returncode != 0
            )
            assert call(9, "open", origin + "/one.html").returncode == 0
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                if "Unshared decoy" in call(9, "get", "title").stdout:
                    break
                time.sleep(0.1)
            else:
                raise AssertionError("Same-tab navigation did not complete")
            print(
                "PASS selected saved ID, same-tab navigation, email, click, snapshot, text, denied alternate IDs/origin/password"
            )
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    check(parser.parse_args().out.resolve())
