"""Check deployed desktop `browser --processes` on a private seat.

Use the release's bin/browser with its sibling halcyon/ directory. The only
pages are loopback fixtures. Browser CLI uses the fixture signer, not the live Pi session.
"""

import argparse
import json
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

from seat import Seat, executable_path, serve_fixtures
from session_store import read_session
from shared_tab_check import (
    AGENT_PANEL,
    CLI_TESTS,
    RequestHandler,
    checked_output,
    cli_command,
    list_rows,
    require,
    wait_for,
    write_fixtures,
    write_restored_session,
)
from test_page_process_exit import web_processes

OWNER = "s1"  # Session ID in the CLI test signer's capability.
SELECTED_PAGE = "/selected.html"
AGENT_PAGE = "/agent-new.html?fixture=processes"


def run_processes(binary, env):
    return subprocess.run(
        [binary, "--processes"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
        timeout=5,
    )


def check_without_browser(binary, env):
    with tempfile.TemporaryDirectory(prefix="browser-processes-offline-") as runtime:
        result = run_processes(binary, {**env, "XDG_RUNTIME_DIR": runtime})
    require(
        result.returncode != 0
        and not result.stdout
        and "processes socket" in result.stderr,
        f"Expected a processes socket error without Browser: {result!r}",
    )


def read_processes(binary, seat):
    groups = json.loads(checked_output(run_processes(binary, seat.env)))
    require(isinstance(groups, list), f"Expected a JSON array: {groups!r}")
    # A spare WebKit process can exist without hosting a main frame.
    live = web_processes(seat)
    pids = set()
    tabs = {}
    for group in groups:
        require(isinstance(group, dict) and group.keys() == {"pid", "tabs"}, group)
        pid = group["pid"]
        require(type(pid) is int and pid in live and pid not in pids, (group, live))
        pids.add(pid)
        require(isinstance(group["tabs"], list) and group["tabs"], group)
        for tab in group["tabs"]:
            require(
                isinstance(tab, dict)
                and tab.keys() == {"id", "kind", "owner_session", "hostname"},
                tab,
            )
            tab_id = tab["id"]
            require(type(tab_id) is int and tab_id >= 0 and tab_id not in tabs, tab)
            tabs[tab_id] = tab
    return tabs


def check_decoy(rows):
    require(len(rows) == 1, f"Expected only the restored Agent decoy: {rows!r}")
    (decoy,) = rows
    require(decoy["url"].endswith("/decoy.html") and decoy["selected"] is False, decoy)
    require(
        "/decoy.html" not in RequestHandler.requests,
        "The sleeping decoy made a request",
    )
    return decoy["id"]


def seed_session(path, origin):
    write_restored_session(path, origin)
    saved = json.loads(path.read_text())
    (window,) = saved["windows"]
    window["tabs"] = [
        tab
        for tab in window["tabs"]
        if tab["id"] == window["active_tab"] or tab["panel"] == AGENT_PANEL
    ]
    path.write_text(json.dumps(saved))


def saved_selection(path, agent_id, selected_url):
    (window,) = read_session(path)["windows"]
    tabs = {tab["id"]: tab["url"] for tab in window["tabs"]}
    if agent_id in tabs and tabs[window["active_tab"]] == selected_url:
        return window
    return None


def exercise(binary, cli, seat, session, origin, agent_url):
    socket_path = seat.runtime / "browser/processes.sock"
    wait_for(socket_path.exists, "Browser did not create processes.sock")
    wait_for(
        lambda: SELECTED_PAGE in RequestHandler.requests, "Selected page did not load"
    )
    decoy_id = check_decoy(
        wait_for(lambda: list_rows(cli, seat), "CLI list did not respond")
    )
    before = wait_for(
        lambda: read_processes(binary, seat), "Selected page had no process"
    )
    mode = socket_path.lstat().st_mode
    require(
        stat.S_ISSOCK(mode) and stat.S_IMODE(mode) == 0o600,
        f"Bad processes.sock mode: {mode:#o}",
    )
    require(len(before) == 1 and decoy_id not in before, before)
    require(check_decoy(list_rows(cli, seat) or []) == decoy_id, "Decoy ID changed")

    def agent_command(*args):
        return checked_output(
            cli_command(cli, seat, "--session", "processes-fixture", *args)
        )

    agent_id = json.loads(agent_command("--json", "tabs", "new", agent_url))["id"]
    wait_for(lambda: AGENT_PAGE in RequestHandler.requests, "Agent page did not load")
    saved = wait_for(
        lambda: saved_selection(session, agent_id, origin + SELECTED_PAGE),
        "The saved session did not contain the opened Agent tab and selected user tab",
    )
    user_id = saved["active_tab"]
    user = {
        "id": user_id,
        "kind": "user",
        "owner_session": None,
        "hostname": "localhost",
    }
    agent = {
        "id": agent_id,
        "kind": "agent",
        "owner_session": OWNER,
        "hostname": "127.0.0.1",
    }
    require(before == {user_id: user}, before)
    opened = read_processes(binary, seat)
    require(opened == {user_id: user, agent_id: agent}, opened)

    agent_command("--tab", str(agent_id), "close")
    after = read_processes(binary, seat)
    require(
        after == before,
        f"Closing the Agent tab did not restore the snapshot: {after!r}",
    )
    require(check_decoy(list_rows(cli, seat) or []) == decoy_id, "Decoy ID changed")


def check(out, binary, cli, cli_tests, halcyon_lib):
    sys.path.insert(0, str(cli_tests))
    from dummy_signer import Signer

    env = {"HOME": str(out), "LD_LIBRARY_PATH": str(halcyon_lib)}
    check_without_browser(binary, env)
    root = out / "web"
    root.mkdir(parents=True)
    write_fixtures(root)
    RequestHandler.requests = []
    session = out / "data/browser/session.json"
    with (
        serve_fixtures(root, handler=RequestHandler) as server,
        tempfile.TemporaryDirectory(prefix="browser-processes-signer-") as signer_home,
    ):
        origin = f"http://localhost:{server.server_port}"
        agent_url = f"http://127.0.0.1:{server.server_port}{AGENT_PAGE}"
        seed_session(session, origin)
        signer = Signer(Path(signer_home))
        signer.pin(out / "config", "browser")
        with Seat([str(binary)], out, scale=1, env=env) as seat:
            seat.signer = signer
            exercise(binary, cli, seat, session, origin, agent_url)
    print(
        "PASS private-seat process PIDs, host-only tab data, Agent ownership and close, "
        "sleeping decoy, socket mode 0600 and failure without Browser"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "out", type=Path, help="new or empty private seat output directory"
    )
    parser.add_argument(
        "--binary", type=executable_path, required=True, help="deployed bin/browser"
    )
    parser.add_argument("--cli", default="browser-cli")
    parser.add_argument(
        "--cli-tests",
        type=Path,
        default=CLI_TESTS,
        help="directory with dummy_signer.py",
    )
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        parser.error(f"output directory must be empty: {out}")
    halcyon_lib = args.binary.parent.parent / "halcyon/lib"
    if not (halcyon_lib / "libWPEWebKit-2.0.so.1").is_file():
        parser.error(f"missing deployed Halcyon library in {halcyon_lib}")
    check(out, args.binary, args.cli, args.cli_tests.resolve(), halcyon_lib)


if __name__ == "__main__":
    main()
