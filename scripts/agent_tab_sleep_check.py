"""Check when a background browser-cli tab sleeps, and what it answers if its page crashes.

With `tabs.auto_sleep_minutes` = 1, and one page resource that never answers:
the page is readable, it stays awake while browser-cli uses it, a crash is
reported and ends with `open`, and an unused tab sleeps.

Build the browser, then run:
    python scripts/agent_tab_sleep_check.py OUT [--browser browser|agent] [--binary PATH]
Uses a private seat, a localhost fixture and a throwaway Ed25519 key.
"""

import argparse
import json
import os
import shutil
import signal
import time
from pathlib import Path

from background_tab_check import PROBE, Signer, wait_for
from seat import TARGET, RangeHandler, Seat, seat_processes, serve_fixtures
from tab_owner_check import APP_IDS, Sessions


class HangingHandler(RangeHandler):
    """Never answers /hang, like a page resource that stalls forever."""

    def do_GET(self):
        if self.path.startswith("/hang"):
            time.sleep(600)
            return
        super().do_GET()


PREFS = '"tabs.auto_sleep_minutes" = 1\n'
IN_USE_SECONDS = 80


def page_processes(seat):
    return {
        pid
        for pid in seat_processes(seat.runtime)
        if "WPEWebProcess" in os.readlink(f"/proc/{pid}/exe")
    }


def is_loaded(sessions, tab):
    return next(row["loaded"] for row in sessions.rows("a") if row["id"] == tab)


def check_action_reply(sessions, tab):
    """An action ends before the request times out, so it cannot act after the reply."""
    for command, argument in (
        ("click", "#missing"),
        ("check", "#missing"),
        ("select", json.dumps({"target": "#missing", "value": "a"})),
    ):
        reply = sessions.reply("a", command, tab, argument)
        assert "target not found" in reply.get("error", ""), (command, reply)
    print("PASS actions on a page with a stalled resource end before the timeout")


def check_tab_in_use(sessions, tab):
    """A mark in the page is lost if the tab sleeps and wakes between two reads."""
    sessions.call("a", "eval", tab, "document.body.dataset.mark = 'kept'")
    read = "document.body.dataset.mark ?? 'lost'"
    deadline = time.monotonic() + IN_USE_SECONDS
    while time.monotonic() < deadline:
        time.sleep(10)
        mark = json.loads(sessions.call("a", "eval", tab, read))
        assert mark == "kept", "the CLI tab slept while browser-cli used it"
    print(f"PASS a CLI tab in use stays awake for {IN_USE_SECONDS} s")


def check_woken_tab(sessions, tab):
    def frames():
        read = "+document.body.dataset.frames"
        return int(sessions.call("a", "eval", tab, read))

    first = frames()
    time.sleep(3)
    assert is_loaded(sessions, tab), "the woken CLI tab slept again at once"
    drawn = frames() - first
    assert drawn > 30, f"the woken page ran {drawn} animation frames in 3 s"
    print(f"PASS a woken CLI tab stays awake and runs animation frames ({drawn} in 3 s)")


def check_crash(sessions, tab, processes, url):
    for pid in processes:
        os.kill(pid, signal.SIGKILL)
    crashed = {"ok": False, "error": "page crashed"}
    wait_for(
        lambda: sessions.reply("a", "title", tab),
        lambda reply: reply == crashed,
        "the crash was not reported",
    )
    for command in ("back", "forward"):
        sessions.call("a", command, tab)
        assert sessions.reply("a", "title", tab) == crashed, command
    sessions.call("a", "open", tab, url)
    sessions.wait_title("a", tab, "Probe")
    print("PASS a crashed page is reported, and open ends that state")


def check(out: Path, app: str, binary: Path, renderer: str):
    web = out / "web"
    web.mkdir(parents=True, exist_ok=True)
    (web / "probe.html").write_text(PROBE + '<img src="/hang">')
    signer = Signer(out, out / "config")
    config = out / "config" / app
    config.mkdir(parents=True, exist_ok=True)
    if app != "browser":
        shutil.copy2(out / "config/browser/signed-picker-pin.txt", config)
    (config / "prefs.toml").write_text(PREFS)
    with (
        serve_fixtures(web, handler=HangingHandler) as server,
        Seat([str(binary)], out, renderer=renderer, scale=1) as seat,
    ):
        url = f"http://localhost:{server.server_port}/probe.html"
        sessions = Sessions(seat.runtime / app / "shared-tab.sock", signer)
        before = page_processes(seat)
        tab = json.loads(sessions.call("a", "new", 0, url))["id"]
        sessions.wait_title("a", tab, "Probe")
        print("PASS a page with a stalled resource is readable")
        processes = page_processes(seat) - before
        assert processes, "the CLI tab has no page process of its own"
        check_action_reply(sessions, tab)
        check_tab_in_use(sessions, tab)
        check_crash(sessions, tab, processes, url)
        wait_for(
            lambda: is_loaded(sessions, tab),
            lambda loaded: not loaded,
            "the unused CLI tab never slept",
            timeout=100,
        )
        print("PASS an unused CLI tab sleeps although its load never finishes")
        sessions.wait_title("a", tab, "Probe")
        check_woken_tab(sessions, tab)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--browser", choices=tuple(APP_IDS), default="browser")
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    parser.add_argument("--renderer", default="gles2")
    args = parser.parse_args()
    check(
        args.out.resolve(), APP_IDS[args.browser], args.binary.resolve(), args.renderer
    )
