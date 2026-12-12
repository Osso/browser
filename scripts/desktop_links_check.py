"""Open desktop links on a private seat and verify the selected tab and CLI scope."""

import argparse
import json
import subprocess
from pathlib import Path

from seat import ROOT, Seat, serve_fixtures
from session_store import database_path, read_session
from shared_tab_check import (
    AGENT_PANEL,
    RequestHandler,
    checked_output,
    cli_command,
    list_rows,
    require,
    wait_for,
    write_fixtures,
    write_restored_session,
)

BROWSER = str(ROOT / "target/release/browser")


def selected_link(session, url):
    if not database_path(session).exists():
        return False
    windows = read_session(session)["windows"]
    if len(windows) != 1:
        return False
    window = windows[0]
    matches = [t for t in window["tabs"] if t["url"] == url]
    if len(matches) != 1:
        return False
    tab = matches[0]
    return (
        tab["id"] == window["active_tab"]
        and tab["panel"] == window["active_panel"] != AGENT_PANEL
        and tab["container"] != "agent"
    )


def check(out):
    root = out / "web"
    root.mkdir(parents=True)
    write_fixtures(root)
    session = out / "data/browser/session.json"
    with serve_fixtures(root, handler=RequestHandler) as server:
        origin = f"http://localhost:{server.server_port}"
        write_restored_session(session, origin)
        saved = json.loads(session.read_text())
        saved["windows"][0].update(active_panel=AGENT_PANEL, active_tab=73)
        session.write_text(json.dumps(saved))
        cold = origin + "/ordinary.html?cold=1&test=2#fragment"
        warm = "https://localhost:1/desktop?warm=1#test"
        with Seat([BROWSER, cold], out, scale=1) as seat:
            wait_for(lambda: selected_link(session, cold), "cold link not selected")
            wait_for(
                lambda: "/ordinary.html?cold=1&test=2" in RequestHandler.requests,
                "no HTTP request",
            )
            before = list_rows("browser-cli", seat)
            require(
                before and len(before) == 1 and before[0]["url"].endswith("decoy.html"),
                before,
            )
            subprocess.run([BROWSER, warm], env=seat.env, timeout=10, check=True)
            wait_for(
                lambda: selected_link(session, warm), "forwarded link not selected"
            )
            tabs = read_session(session)["windows"][0]["tabs"]
            require(len(tabs) == 5 and any(t["url"] == cold for t in tabs), tabs)
            after = json.loads(
                checked_output(
                    cli_command("browser-cli", seat, "--json", "tabs", "list")
                )
            )
            require([t["id"] for t in after] == [before[0]["id"]], after)
            print(
                "PASS cold HTTP from Agent selection, warm HTTPS, restored session, ordinary tab selection and CLI isolation"
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    check(parser.parse_args().out.resolve())
