"""Check that a Pi session reaches only the browser-cli tabs that it owns.

Two signed sessions use one browser. The check covers listing, page commands, dialogs,
closing, a tab that a page opened, a tab without an owner, and a browser restart.

Build the browser, then run:
    python scripts/tab_owner_check.py OUT --browser browser|agent --binary PATH
Uses a private seat, a localhost fixture and a throwaway Ed25519 key.
"""

import argparse
import json
import shutil
import socket
import sqlite3
from pathlib import Path

from background_tab_check import Signer, wait_for
from seat import Seat, serve_fixtures

PAGES = {
    "user": "<title>User</title>",
    "one": "<title>One</title><a id=popup target=_blank href=popup.html>Popup</a>",
    "two": "<title>Two</title>",
    "popup": """<title>Popup</title><button id=ask onclick="alert('hello')">Ask</button>""",
}
APP_IDS = {"browser": "browser", "agent": "browser-agent"}


class Sessions:
    """Sends requests to one browser as several Pi sessions."""

    def __init__(self, path: Path, signer: Signer):
        self.path = path
        self.signer = signer
        wait_for(path.exists, bool, "shared-tab socket", timeout=20)

    def reply(self, session, command, tab=0, argument="", **extra):
        request = {"tab": tab, "command": command, "argument": argument, **extra}
        request["capability"] = self.signer.token(request, session)
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(10)
            client.connect(str(self.path))
            client.sendall(json.dumps(request).encode() + b"\n")
            return json.loads(client.makefile().readline())

    def call(self, session, command, tab=0, argument="", **extra):
        reply = self.reply(session, command, tab, argument, **extra)
        assert reply["ok"], (session, command, reply)
        return reply["result"]

    def rows(self, session):
        return json.loads(self.call(session, "list"))

    def pages(self, session):
        return sorted(Path(row["url"]).stem for row in self.rows(session) if row["url"])

    def wait_title(self, session, tab, title):
        wait_for(
            lambda: self.call(session, "title", tab),
            lambda value: value == title,
            f"{title} did not load",
        )

    def check_refused(self, session, row):
        instance = {"instance": row["instance"]}
        for command, argument in (
            ("url", ""),
            ("title", ""),
            ("eval", "document.title"),
            ("snapshot", ""),
            ("screenshot", ""),
            ("open", "http://localhost/"),
            ("reload", ""),
            ("downloads", ""),
            ("dialog", ""),
            ("close", ""),
        ):
            reply = self.reply(session, command, row["id"], argument, **instance)
            assert reply == {"ok": False, "error": "unknown tab"}, (command, reply)


def check_tab_without_owner(sessions: Sessions, origin: str):
    [blank] = sessions.rows("a")
    sessions.call("a", "open", blank["id"], f"{origin}/user.html")
    sessions.wait_title("b", blank["id"], "User")
    print("PASS a tab without an owner is open to both sessions")


def check_owned_tabs(sessions: Sessions, origin: str, shared: list[str]):
    one, two = (
        json.loads(sessions.call(session, "new", 0, f"{origin}/{page}.html"))
        for session, page in (("a", "one"), ("b", "two"))
    )
    sessions.wait_title("a", one["id"], "One")
    sessions.wait_title("b", two["id"], "Two")
    assert sessions.pages("a") == sorted([*shared, "one"]), sessions.rows("a")
    assert sessions.pages("b") == sorted([*shared, "two"]), sessions.rows("b")
    sessions.check_refused("b", one)
    sessions.check_refused("a", two)
    print("PASS each session lists and drives only its own tab")

    [popup] = json.loads(sessions.call("a", "click", one["id"], "#popup"))["opened"]
    assert popup["opener"] == one["id"], popup
    sessions.wait_title("a", popup["id"], "Popup")
    sessions.check_refused("b", popup)
    sessions.call("a", "click", popup["id"], "#ask")
    instance = {"instance": popup["instance"]}
    dialog = json.loads(sessions.call("a", "dialog", popup["id"], **instance))
    assert dialog and dialog["text"] == "hello", dialog
    answer = json.dumps({"action": "dismiss", "id": dialog["id"]})
    sessions.call("a", "dialog_reply", popup["id"], answer, **instance)
    print("PASS a tab opened by a page belongs to the session of its opener")


def check_restored_tabs(sessions: Sessions, shared: list[str]):
    assert sessions.pages("a") == sorted([*shared, "one", "popup"]), sessions.rows("a")
    assert sessions.pages("b") == sorted([*shared, "two"]), sessions.rows("b")
    [two] = [row for row in sessions.rows("b") if row["url"].endswith("/two.html")]
    sessions.check_refused("a", two)
    assert json.loads(sessions.call("b", "eval", two["id"], "document.title")) == "Two"
    sessions.call("b", "close", two["id"])
    assert sessions.pages("b") == shared, sessions.rows("b")
    print("PASS owners survive a browser restart")


def check_popup_in_ordinary_panel(sessions: Sessions, database: Path, origin: str):
    """The setting places page-opened tabs in the active panel, not the Agent panel."""
    one = json.loads(sessions.call("a", "new", 0, f"{origin}/one.html"))
    sessions.wait_title("a", one["id"], "One")
    opened = json.loads(sessions.call("a", "click", one["id"], "#popup"))["opened"]
    assert opened == [], opened

    def saved_owners():
        with sqlite3.connect(f"file:{database}?mode=ro", uri=True) as connection:
            rows = connection.execute("SELECT url, cli_owner FROM tabs WHERE url != ''")
            return {Path(url).stem: owner for url, owner in rows}

    wait_for(
        saved_owners,
        lambda owners: owners == {"one": "a", "popup": None},
        "wrong saved owners",
    )
    print("PASS a page-opened tab in an ordinary panel has no owner")


def check(out: Path, app: str, binary: Path):
    web = out / "web"
    web.mkdir(parents=True)
    for name, page in PAGES.items():
        (web / f"{name}.html").write_text(f"<!doctype html>{page}")
    signer = Signer(out, out / "config")
    if app != "browser":
        config = out / "config" / app
        config.mkdir(parents=True)
        shutil.copy2(out / "config/browser/signed-picker-pin.txt", config)
    # The flat Agent build also lists its first tab, which no session opened.
    shared = ["user"] if app == "browser-agent" else []
    with serve_fixtures(web) as server:
        origin = f"http://localhost:{server.server_port}"
        with Seat([str(binary)], out, renderer="pixman", scale=1) as seat:
            sessions = Sessions(seat.runtime / app / "shared-tab.sock", signer)
            if shared:
                check_tab_without_owner(sessions, origin)
            check_owned_tabs(sessions, origin, shared)
        with Seat([str(binary)], out, renderer="pixman", scale=1) as seat:
            sessions = Sessions(seat.runtime / app / "shared-tab.sock", signer)
            check_restored_tabs(sessions, shared)
        if app != "browser":
            return
        (out / "config/browser/prefs.toml").write_text(
            '"tabs.move_new_tab_parent_active_panel" = true\n'
        )
        database = out / "data/browser/session.sqlite"
        for path in database.parent.glob("session.sqlite*"):
            path.unlink()
        with Seat([str(binary)], out, renderer="pixman", scale=1) as seat:
            sessions = Sessions(seat.runtime / app / "shared-tab.sock", signer)
            check_popup_in_ordinary_panel(sessions, database, origin)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--browser", choices=tuple(APP_IDS), required=True)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    check(args.out.resolve(), APP_IDS[args.browser], args.binary.resolve())
