"""Check that a background tab that browser-cli opens in the Agent panel
auto-sleeps after `tabs.auto_sleep_minutes`, even though one of its page
resources never answers, so its load never finishes.

Build the desktop browser, then run:
    python scripts/agent_tab_sleep_check.py OUT [--binary PATH]
Uses a private seat, a localhost fixture and a throwaway Ed25519 key.
"""

import argparse
import json
import time
from pathlib import Path

from background_tab_check import PROBE, Signer, call, wait_for
from seat import TARGET, RangeHandler, Seat, serve_fixtures


class HangingHandler(RangeHandler):
    """Never answers /hang, like a page resource that stalls forever."""

    def do_GET(self):
        if self.path.startswith("/hang"):
            time.sleep(600)
            return
        super().do_GET()


PREFS = '"tabs.auto_sleep_minutes" = 1\n'


def check(out: Path, binary: Path, renderer: str):
    web = out / "web"
    web.mkdir(parents=True, exist_ok=True)
    (web / "probe.html").write_text(PROBE + '<img src="/hang">')
    (web / "shown.html").write_text("<!doctype html><title>Shown</title><p>Shown tab")
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True, exist_ok=True)
    prefs.write_text(PREFS)
    with serve_fixtures(web, handler=HangingHandler) as server:
        origin = f"http://localhost:{server.server_port}"
        signer = Signer(out, out / "config")
        with Seat(
            [str(binary), f"{origin}/shown.html"], out, renderer=renderer, scale=1
        ) as seat:
            socket_path = seat.runtime / "browser/shared-tab.sock"
            wait_for(socket_path.exists, bool, "shared-tab socket", timeout=20)
            row = json.loads(
                call(
                    seat,
                    signer,
                    {"tab": 0, "command": "new", "argument": f"{origin}/probe.html"},
                )
            )
            tab = row["id"]
            rows = lambda: json.loads(call(seat, signer, {"tab": 0, "command": "list"}))
            row = lambda: next(r for r in rows() if r["id"] == tab)
            loaded = lambda: row()["loaded"]
            title = wait_for(
                lambda: row()["title"],
                lambda title: title == "Probe",
                "the CLI tab did not load",
            )
            print(f"CLI tab {tab} ({title}) loaded={loaded()}")
            wait_for(
                loaded,
                lambda value: value is False,
                "the CLI tab never slept",
                timeout=100,
            )
            print(
                "PASS background CLI tab auto-slept after tabs.auto_sleep_minutes = 1"
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "release/browser")
    parser.add_argument("--renderer", default="gles2")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve(), args.renderer)
