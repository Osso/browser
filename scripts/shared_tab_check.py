"""Check shared CLI tab discovery and background control on a private seat."""

import argparse
import http.server
import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import ClassVar

from links_check import navigate
from seat import ROOT, Seat, serve_fixtures
from session_store import read_session

BINARY = ROOT / "target/release/browser"
# The test signer of the browser-cli repository.
CLI_TESTS = ROOT.parents[1] / "cli/browser-cli/tests"


class RequestHandler(http.server.SimpleHTTPRequestHandler):
    requests: ClassVar[list[str]] = []

    def do_GET(self):
        self.requests.append(self.path)
        super().do_GET()

    def log_message(self, *_args):
        pass


def require(condition, detail):
    if not condition:
        raise AssertionError(detail)


def checked_output(result):
    require(result.returncode == 0, f"{result.args}: {result.stderr}")
    return result.stdout.strip()


def cli_command(cli, seat, *args):
    env = dict(seat.env)
    env.pop("BROWSER_CLI_SESSION", None)
    env.pop("BROWSER_CLI_TAB", None)
    if signer := getattr(seat, "signer", None):
        # The stand-in signer comes first; `check` pins its key in the seat.
        env["PATH"] = f"{signer.home}:{env['PATH']}"
    return subprocess.run(
        [cli, "--browser", "browser", *args],
        check=False,
        env=env,
        capture_output=True,
        text=True,
        timeout=8,
    )


AGENT_PANEL = "panel-4"


def write_restored_session(session_path, origin):
    session_path.parent.mkdir(parents=True)
    tab = lambda id, panel, page, title: {
        "id": id,
        "panel": panel,
        "url": f"{origin}/{page}",
        "title": title,
    }
    session_path.write_text(
        json.dumps(
            {
                "windows": [
                    {
                        "active_tab": 9,
                        "active_panel": "tabs",
                        "panels": [
                            {"id": "tabs", "active_tab": 9},
                            {"id": AGENT_PANEL, "active_tab": 73},
                        ],
                        "tabs": [
                            tab(41, "tabs", "ordinary.html", "Ordinary"),
                            tab(9, "tabs", "selected.html", "Selected"),
                            tab(73, AGENT_PANEL, "decoy.html", "Background decoy"),
                        ],
                    }
                ]
            }
        )
    )


def active_url(session_path):
    """The saved active tab's URL; saved tab IDs are not runtime CLI IDs."""
    window = read_session(session_path)["windows"][0]
    return next(t["url"] for t in window["tabs"] if t["id"] == window["active_tab"])


def history_text(out):
    path = out / "data/browser/history.jsonl"
    return path.read_text() if path.exists() else ""


def wait_for(condition, detail, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = condition()
        if value:
            return value
        time.sleep(0.2)
    raise AssertionError(detail() if callable(detail) else detail)


def list_rows(cli, seat, *session):
    result = cli_command(cli, seat, *session, "--json", "tabs", "list")
    if result.returncode != 0:
        return None
    try:
        return json.loads(result.stdout)
    except json.JSONDecodeError:
        return None


def write_fixtures(root):
    (root / "resource.js").write_text("// Resource timing fixture")
    (root / "decoy.html").write_text(
        """<title>Background decoy</title>
        <script src="/resource.js"></script>
        <div id=root><label>Identifier<input type=email></label></div>
        <button id=save onclick="document.querySelector('output').textContent=document.querySelector('input').value">Save</button>
        <output>Waiting</output><p id=key>Waiting for key</p>
        <script>document.addEventListener('keydown', e => { if (e.isTrusted) document.querySelector('#key').textContent=e.key; });</script>"""
    )
    (root / "selected.html").write_text("<title>Selected restored document</title>")
    (root / "ordinary.html").write_text("<title>Ordinary</title>")
    (root / "agent-new.html").write_text("<title>Agent new tab</title>")
    (root / "private.html").write_text("<title>Private fixture</title>Private fixture")


def check_agent_scope(cli, seat, out):
    """Only Agent-panel tabs are listed or reachable, even by a known ID."""
    rows = wait_for(
        lambda: list_rows(cli, seat),
        "Shared tab list did not respond",
    )
    require(len(rows) == 1, f"Expected only the Agent-panel tab: {rows!r}")
    decoy = rows[0]
    require(decoy["url"].endswith("/decoy.html"), rows)
    require({"id", "title", "url", "selected"} <= set(decoy), rows)
    require(decoy["selected"] is False, rows)
    require(
        "/decoy.html" not in RequestHandler.requests,
        "The decoy loaded before CLI inspection; it was not an unloaded-tab check",
    )
    bad_id = cli_command(cli, seat, "--tab", "invalid-runtime-tab-id", "get", "title")
    require(bad_id.returncode != 0, "An invalid runtime tab ID was accepted")
    wait_for(
        lambda: "/selected.html" in history_text(out),
        "The active ordinary tab was not recorded in history",
    )
    return decoy


def check_page_inspection(session_call):
    def evaluate(script):
        return json.loads(checked_output(session_call("eval", script)))

    snapshot = json.loads(
        checked_output(session_call("snapshot", "--interactive", "--compact"))
    )
    require(
        any(
            row["label"] == "Save"
            and row["role"] == "button"
            and row["selector"] == "#save"
            for row in snapshot
        ),
        snapshot,
    )
    require(evaluate("document.title") == "Background decoy", "Wrong eval target")
    require(
        evaluate("document.getElementById('root').childElementCount") == 1,
        "Wrong child count",
    )
    entries = evaluate(
        "performance.getEntriesByType('resource')"
        ".filter(r => r.name.endsWith('/resource.js'))"
        ".map(r => ['responseStatus' in r, r.responseStatus, r.duration])"
    )
    require(len(entries) == 1, entries)
    has_status, status, duration = entries[0]
    require(status == (200 if has_status else None), entries)
    require(duration >= 0, entries)
    print(
        f"Resource count={len(entries)} duration={duration}ms responseStatus={status}"
    )
    error = session_call("eval", "throw new Error('fixture')")
    require(error.returncode != 0 and not error.stdout, error)


def check_background_session(cli, seat, session_path, before):
    first = str(list_rows(cli, seat)[0]["id"])
    checked_output(
        cli_command(cli, seat, "--session", "fixture", "tabs", "switch", first)
    )
    require(
        active_url(session_path) == before,
        "Binding a CLI session changed the browser's active tab",
    )
    marked = list_rows(cli, seat, "--session", "fixture")
    require(marked and marked[0]["selected"] is True, marked)

    def session_call(*args):
        return cli_command(cli, seat, "--session", "fixture", *args)

    wait_for(
        lambda: "Background decoy" in session_call("get", "title").stdout,
        "Session index 0 did not bind to the background decoy",
    )
    check_page_inspection(session_call)
    checked_output(session_call("fill", "input[type=email]", "owner@example.test"))
    checked_output(session_call("click", "#save"))
    result = checked_output(session_call("get", "text", "output"))
    require(
        "owner@example.test" in result, f"Background page interaction failed: {result}"
    )
    checked_output(session_call("press", "Enter"))
    key = checked_output(session_call("get", "text", "#key"))
    require(key == "Enter", f"Unexpected key: {key!r}")
    require(
        active_url(session_path) == before,
        "Background page interaction changed the browser's active tab",
    )


def check_new_tab(cli, seat, session_path, out, origin, before):
    """`tabs new` opens a background Agent-panel tab that history does not record."""
    created = json.loads(
        checked_output(
            cli_command(cli, seat, "--json", "tabs", "new", origin + "/agent-new.html")
        )
    )
    require(created["url"].endswith("/agent-new.html") or created["url"] == "", created)
    require(isinstance(created["loaded"], bool), created)
    wait_for(
        lambda: (
            "Agent new tab"
            in cli_command(
                cli, seat, "--tab", str(created["id"]), "get", "title"
            ).stdout
        ),
        "The new Agent tab did not load",
    )
    rows = list_rows(cli, seat)
    require(
        [row["url"].rsplit("/", 1)[-1] for row in rows]
        == ["decoy.html", "agent-new.html"],
        f"The new tab must be listed after the decoy: {rows!r}",
    )
    saved = wait_for(
        lambda: next(
            (
                t
                for t in read_session(session_path)["windows"][0]["tabs"]
                if t["url"].endswith("/agent-new.html")
            ),
            None,
        ),
        "The new tab was not saved in the session",
    )
    require(saved["panel"] == AGENT_PANEL, f"New tab saved outside Agent: {saved!r}")
    require(active_url(session_path) == before, "tabs new changed the active tab")
    time.sleep(1)
    require(
        "/agent-new.html" not in history_text(out),
        "An Agent-panel visit was written to history",
    )
    return created


def check_runtime_targets(cli, seat, path, out, origin, agent_ids):
    # The first save after tabs new contains runtime IDs, not the original import IDs.
    tabs = read_session(path)["windows"][0]["tabs"]
    agents = [tab for tab in tabs if tab["panel"] == AGENT_PANEL]
    require({str(t["id"]) for t in agents} == agent_ids, agents)
    for tab in agents:
        require(tab["container"] == "agent", tab["id"])
        require(tab["history"] is None, f"Agent history persisted for {tab['id']}")
    ordinary = [tab for tab in tabs if tab["panel"] == "tabs"]
    require(len(ordinary) == 2, ordinary)
    require(any(tab["history"] for tab in ordinary), "No ordinary navigation history")
    denied = out / "denied.jpg"
    for tab in ordinary:
        for action in [
            ("get", "title"),
            ("close",),
            ("get", "text"),
            ("eval", "document.title"),
            ("snapshot", "--interactive", "--compact"),
            ("click", "#save"),
            ("open", origin + "/denied.html"),
            ("screenshot", str(denied)),
        ]:
            result = cli_command(cli, seat, "--tab", str(tab["id"]), *action)
            require(
                result.returncode != 0 and "unknown tab" in result.stderr,
                f"Expected the browser to refuse {action} on tab {tab['id']}: {result}",
            )
    require(not denied.exists(), "Screenshot of an ordinary page was saved")
    require("/denied.html" not in RequestHandler.requests, "Ordinary tab navigated")


def check_private_exclusion(cli, seat, origin, expected_ids):
    seat.key("p", ("ctrl", "shift"))
    wait_for(
        lambda: len(json.loads(seat.run("niri", "msg", "--json", "windows"))) == 2,
        "Private fixture window did not open",
        timeout=8,
    )
    navigate(seat, origin + "/private.html")
    wait_for(
        lambda: "/private.html" in RequestHandler.requests,
        "Private page failed to load",
        timeout=8,
    )
    public = json.loads(
        checked_output(cli_command(cli, seat, "--json", "tabs", "list"))
    )
    require({str(r["id"]) for r in public} == expected_ids, public)
    require(all("/private.html" not in r["url"] for r in public), public)


def check(out, binary=BINARY, cli="browser-cli", cli_tests=CLI_TESTS):
    sys.path.append(str(cli_tests))
    from dummy_signer import Signer

    root = out / "web"
    root.mkdir(parents=True)
    write_fixtures(root)
    RequestHandler.requests = []
    session_path = out / "data/browser/session.json"
    with serve_fixtures(root, handler=RequestHandler) as server:
        origin = f"http://localhost:{server.server_port}"
        write_restored_session(session_path, origin)
        with (
            tempfile.TemporaryDirectory() as signer_home,
            Seat([str(binary)], out, scale=1) as seat,
        ):
            seat.signer = Signer(Path(signer_home))
            seat.signer.pin(seat.env["XDG_CONFIG_HOME"], "browser")
            decoy = check_agent_scope(cli, seat, out)
            before = wait_for(
                lambda: (
                    (url := active_url(session_path)).endswith("/selected.html") and url
                ),
                "The restored active tab changed",
            )
            check_background_session(cli, seat, session_path, before)
            created = check_new_tab(cli, seat, session_path, out, origin, before)
            agent_ids = {str(decoy["id"]), str(created["id"])}
            check_runtime_targets(cli, seat, session_path, out, origin, agent_ids)
            check_private_exclusion(cli, seat, origin, agent_ids)
            checked_output(cli_command(cli, seat, "--tab", str(created["id"]), "close"))
            remaining = json.loads(
                checked_output(cli_command(cli, seat, "--json", "tabs", "list"))
            )
            require([row["id"] for row in remaining] == [decoy["id"]], remaining)
            print(
                "PASS Agent-panel scope (ordinary tabs unlisted and unreachable by ID), "
                "compact snapshot, title/DOM/resource eval, script errors, unloaded-tab discovery, "
                "invalid ID rejection, background session switching "
                "and interaction without changing the active tab, trusted Enter, tabs new in "
                "the Agent panel without a history record, and private-window exclusion"
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=BINARY)
    parser.add_argument("--cli", default="browser-cli")
    parser.add_argument("--cli-tests", type=Path, default=CLI_TESTS)
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve(), args.cli, args.cli_tests)
