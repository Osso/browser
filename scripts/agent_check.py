"""Exercise the installed CLI against the agent build on a private Cage seat."""

import argparse
import json
import time
from pathlib import Path

from PIL import Image

from seat import ROOT, Seat, serve_fixtures
from session_store import read_session


def wait_for(read, description):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if value := read():
            return value
        time.sleep(0.1)
    raise AssertionError(f"Timed out: {description}")


def pages(root):
    root.mkdir(parents=True)
    (root / "first.html").write_text(
        '<title>First</title><body style="background:#c03030">'
        '<a id="next" href="second.html">Next page</a>'
    )
    (root / "second.html").write_text(
        '<title>Second</title><body style="background:#3050c0">'
        '<p id="result">Second page</p>'
    )


def exercise_cli(seat, origin):
    seat.env.pop("BROWSER_CLI_TAB", None)
    seat.env.update(BROWSER_CLI_BROWSER="agent", BROWSER_CLI_SESSION="fixture")

    def call(*args):
        return seat.run("browser-cli", *args).strip()

    rows = json.loads(call("--json", "tabs", "list"))
    assert len(rows) == 1 and not rows[0]["selected"], rows
    call("open", origin + "/first.html")
    call("wait", "#next")
    assert "Next page" in call("snapshot", "--interactive", "--compact")
    call("click", "#next")
    wait_for(lambda: call("get", "title") == "Second", "click destination")
    assert call("get", "text", "#result") == "Second page"
    call("back")
    wait_for(lambda: call("get", "title") == "First", "Back")
    call("forward")
    wait_for(lambda: call("get", "title") == "Second", "Forward")
    call("reload")
    call("wait", "#result")
    shot = seat.out / "second.jpg"
    call("screenshot", str(shot))
    with Image.open(shot) as image:
        assert image.format == "JPEG" and image.width > 800, image.size
        red, green, blue = image.getpixel((image.width // 2, image.height // 2))
        assert blue > red + 80 and blue > green + 60, (red, green, blue)
    rows = json.loads(call("--json", "tabs", "list"))
    assert len(rows) == 2 and rows[1]["selected"], rows
    assert rows[1]["url"] == origin + "/second.html", rows
    return rows


def check_profile(out, rows):
    data = out / "data/browser-agent"

    def saved_window():
        windows = read_session(data)["windows"]
        if windows and [tab["url"] for tab in windows[0]["tabs"]] == [
            r["url"] for r in rows
        ]:
            return windows[0]
        return None

    saved = wait_for(saved_window, "flat tab list on disk")
    assert len(saved["panels"]) == 1, saved["panels"]
    for tab in saved["tabs"]:
        assert tab["panel"] == saved["active_panel"] and tab["parent"] is None, tab
        assert tab["container"] is None and tab["history"] is None, tab
    for path in [
        data / "history.jsonl",
        data / "bookmarks.json",
        data / "containers",
        out / "config/browser-agent/containers.toml",
    ]:
        assert not path.exists(), path
    for root in ("config", "data", "cache"):
        assert not (out / root / "browser").exists(), root


def check(binary, out):
    root = out / "web"
    pages(root)
    with serve_fixtures(root) as server, Seat([str(binary)], out) as seat:
        socket = seat.runtime / "browser-agent/shared-tab.sock"
        wait_for(socket.is_socket, "agent socket")
        assert socket.stat().st_mode & 0o777 == 0o600
        assert not (seat.runtime / "browser/shared-tab.sock").exists()
        rows = exercise_cli(seat, f"http://localhost:{server.server_port}")
        check_profile(out, rows)
        seat.screenshot("flat-sidebar")
    print("PASS agent CLI navigation, screenshot, session isolation and flat list")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--binary", type=Path, default=ROOT / "target/agent/release/browser"
    )
    args = parser.parse_args()
    check(args.binary.resolve(), args.out.resolve())
