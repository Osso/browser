"""Check that `click` and `press` reply at once when the page cannot answer:
it shows a JavaScript dialog, navigates, or closes its own tab.

Build the browser, then run:
    python scripts/click_reply_check.py OUT --browser browser|agent --binary PATH
Uses a private seat, a localhost fixture and a throwaway Ed25519 key.
"""

import argparse
import json
import shutil
import socket
import time
from pathlib import Path

from background_tab_check import Signer, wait_for
from seat import Seat, serve_fixtures

PAGE = """<!doctype html><title>Replies</title>
<button id=alert onclick="alert('one'); document.title = 'Closed'">Alert</button>
<input id=field onkeydown="if (event.key === 'q') confirm('two')">
<a id=popup target=_blank href="popup.html">Popup</a>
<a id=next href="next.html">Next</a>"""
POPUP = """<!doctype html><title>Popup</title>
<button id=close onclick="window.close()">Close</button>"""
APP_IDS = {"browser": "browser", "agent": "browser-agent"}
# A page that cannot answer holds a reply for one second.
PROMPT_REPLY = 0.9


def check(out: Path, app: str, binary: Path):
    web = out / "web"
    web.mkdir(parents=True)
    for name, text in (
        ("page", PAGE),
        ("popup", POPUP),
        ("next", "<title>Next</title>"),
    ):
        (web / f"{name}.html").write_text(text)
    signer = Signer(out, out / "config")
    config = out / "config" / app
    if app != "browser":
        config.mkdir(parents=True)
        shutil.copy2(out / "config/browser/signed-picker-pin.txt", config)
    with (
        serve_fixtures(web) as server,
        Seat([str(binary)], out, renderer="pixman", scale=1) as seat,
    ):
        path = seat.runtime / app / "shared-tab.sock"
        wait_for(path.exists, bool, "shared-tab socket", timeout=20)

        def call(command, tab, argument="", **extra):
            request = {"tab": tab, "command": command, "argument": argument, **extra}
            request["capability"] = signer.token(request)
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(10)
                client.connect(str(path))
                client.sendall(json.dumps(request).encode() + b"\n")
                reply = json.loads(client.makefile().readline())
            assert reply["ok"], (command, reply)
            return reply["result"]

        def timed(command, tab, argument):
            started = time.monotonic()
            result = call(command, tab, argument)
            elapsed = time.monotonic() - started
            assert elapsed < PROMPT_REPLY, (command, argument, elapsed)
            print(f"  {command} {argument}: {elapsed:.2f} s")
            return result

        def dismiss_dialog(text):
            target = {"instance": row["instance"]}
            dialog = json.loads(call("dialog", tab, **target))
            assert dialog and dialog["text"] == text, dialog
            answer = json.dumps({"action": "dismiss", "id": dialog["id"]})
            call("dialog_reply", tab, answer, **target)

        origin = f"http://localhost:{server.server_port}"
        row = json.loads(call("new", 0, f"{origin}/page.html"))
        tab = row["id"]
        wait_for(
            lambda: call("title", tab), lambda t: t == "Replies", "page did not load"
        )

        assert json.loads(timed("click_direct", tab, "#alert")) == {"opened": []}
        dismiss_dialog("one")
        wait_for(
            lambda: call("title", tab), lambda t: t == "Closed", "alert did not return"
        )
        call("click", tab, "#field")
        timed("press", tab, "q")
        dismiss_dialog("two")
        print("PASS a dialog ends the wait of click and press")

        [popup] = json.loads(call("click", tab, "#popup"))["opened"]
        assert popup["opener"] == tab, popup
        wait_for(lambda: call("title", popup["id"]), lambda t: t == "Popup", "no popup")
        assert json.loads(timed("click_direct", popup["id"], "#close")) == {"opened": []}
        rows = lambda: [r["id"] for r in json.loads(call("list", 0))]
        wait_for(rows, lambda ids: popup["id"] not in ids, "the popup stayed open")
        print("PASS a click that closes its own tab gets a reply")

        assert json.loads(timed("click_direct", tab, "#next")) == {"opened": []}
        wait_for(lambda: call("title", tab), lambda t: t == "Next", "no navigation")
        print("PASS a navigation does not hold the reply")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--browser", choices=tuple(APP_IDS), required=True)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    check(args.out.resolve(), APP_IDS[args.browser], args.binary.resolve())
