"""A page that blurs its focused element while it unloads must not crash its page process.

Closes one such tab and lets another go to sleep, in a private seat. Usage:
unload_blur_check.py OUT [--binary PATH]
"""

import argparse
import json
import time
from pathlib import Path

from agent_tab_sleep_check import PREFS, is_loaded, page_processes
from background_tab_check import Signer, wait_for
from seat import TARGET, RangeHandler, Seat, serve_fixtures
from tab_owner_check import Sessions

PAGE = """<!doctype html><title>Blur</title><input id=a>
<script>addEventListener('pagehide', () => document.activeElement.blur())</script>"""
CRASH_DELAY_SECONDS = 4


def close(sessions, tab):
    sessions.call("a", "close", tab)


def wait_for_sleep(sessions, tab):
    wait_for(
        lambda: is_loaded(sessions, tab), lambda loaded: not loaded, "the tab did not sleep", timeout=150
    )


def check_unload(seat, sessions, url, name, unload):
    before = page_processes(seat)
    tab = json.loads(sessions.call("a", "new", 0, url))["id"]
    sessions.wait_title("a", tab, "Blur")
    sessions.call("a", "click", tab, "#a")
    focused = sessions.call("a", "eval", tab, "document.activeElement.id")
    assert "a" in focused, f"{name}: the input has no focus: {focused}"
    processes = page_processes(seat) - before
    assert processes, f"{name}: found no page process of the tab"
    unload(sessions, tab)
    time.sleep(CRASH_DELAY_SECONDS)
    stopped = processes - page_processes(seat)
    assert not stopped, f"{name}: page process stopped: {stopped}"
    print("PASS", name, flush=True)


def check(out, binary):
    web = out / "web"
    web.mkdir(parents=True)
    (web / "blur.html").write_text(PAGE)
    signer = Signer(out, out / "config")
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(PREFS)
    with (
        serve_fixtures(web, handler=RangeHandler) as server,
        Seat([str(binary)], out, renderer="gles2", scale=1) as seat,
    ):
        sessions = Sessions(seat.runtime / "browser/shared-tab.sock", signer)
        # Two sites, because WebKit keeps the first tab's process for the next page of its site.
        for host, name, unload in (
            ("localhost", "close", close),
            ("127.0.0.1", "sleep", wait_for_sleep),
        ):
            url = f"http://{host}:{server.server_port}/blur.html"
            check_unload(seat, sessions, url, name, unload)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve())


if __name__ == "__main__":
    main()
