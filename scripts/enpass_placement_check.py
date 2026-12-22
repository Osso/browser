"""Check that the Enpass passkey dialog opens over the Browser window that asked.

Run: python scripts/enpass_placement_check.py OUT --binary BROWSER --enpass ENPASS_GUI
Uses a private seat, a synthetic vault and two side-by-side Browser windows. The
asking window loses the focus before the user selects Enpass in its chooser.
"""

import argparse
import json
import socket
import struct
import tempfile
import threading
import time
from pathlib import Path

from enpass_check import (
    PASSKEY_APP,
    RP,
    VAULT_APP,
    prepare_browser_desktop,
    prepare_vault,
    start_vault,
    unlock_fixture,
    wait_dialog_closed,
    wait_text,
    window_center,
    windows_of,
)
from links_check import navigate
from seat import ROOT, Seat, serve_fixtures
from sidebar_check import words

FIXTURE_TITLE = "Enpass cancellation test"
CARD = (440, 240)


def wait_for(read, description, timeout=10):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if value := read():
            return value
        time.sleep(0.1)
    raise AssertionError(f"Timed out: {description}")


def action(seat, *args):
    seat.run("niri", "msg", "action", *args)


def browser_window(seat, window_id):
    return next(w for w in windows_of(seat, "browser") if w["id"] == window_id)


def focus_window(seat, window_id):
    action(seat, "focus-window", "--id", str(window_id))
    wait_for(
        lambda: browser_window(seat, window_id)["is_focused"], f"focus {window_id}"
    )
    time.sleep(0.4)


def load(seat, window_id, url, title):
    focus_window(seat, window_id)
    navigate(seat, url)
    wait_for(lambda: title in browser_window(seat, window_id)["title"], title)
    time.sleep(0.5)


def open_side_by_side(seat):
    (left,) = seat.window_ids("browser")
    seat.key("n", ("ctrl",))
    ids = wait_for(
        lambda: len(ids := seat.window_ids("browser")) == 2 and ids, "second window"
    )
    (right,) = set(ids) - {left}
    for window_id in (left, right):
        action(seat, "set-window-width", "--id", str(window_id), "50%")
    # Two half-width windows fit once niri scrolls back to the left one. A window
    # outside the view has no position.
    focus_window(seat, left)
    wait_for(
        lambda: (
            [
                browser_window(seat, i)["layout"]["tile_pos_in_workspace_view"]
                for i in (left, right)
            ]
            == [[0, 0], [640, 0]]
        ),
        "two windows side by side",
    )
    return left, right


def click_word_in(seat, name, box, word):
    """Click the lowest match, because the chooser's buttons are its last row."""

    def targets():
        found = words(seat.screenshot(name), box, factor=3, psm=6)
        return [(x, y) for text, x, y in found if text == word]

    x, y = max(wait_for(targets, f"{word} in {name}"), key=lambda target: target[1])
    seat.click(x + 8, y)


def select_enpass(seat, name, asking, other):
    """Ask in one window, use the other one, then select Enpass in the first."""
    focus_window(seat, asking)
    x, y = map(int, window_center(browser_window(seat, asking)))
    # The page starts right of the 204 px sidebar and below the toolbar.
    left = x - browser_window(seat, asking)["layout"]["window_size"][0] // 2 + 204
    click_word_in(seat, f"{name}-page", (left, 50, 420, 200), "Request")
    card = (x - CARD[0] // 2, y - CARD[1] // 2, *CARD)
    wait_for(
        lambda: any(
            word == "Enpass"
            for word, _, _ in words(seat.screenshot(f"{name}-chooser"), card, psm=6)
        ),
        f"{name} chooser",
    )
    focus_window(seat, other)
    if browser_window(seat, asking)["is_focused"]:
        raise AssertionError(f"{name}: the asking window kept the focus")
    workspace = browser_window(seat, asking)["workspace_id"]
    if workspace != browser_window(seat, other)["workspace_id"]:
        workspaces = json.loads(seat.run("niri", "msg", "--json", "workspaces"))
        index = next(w["idx"] for w in workspaces if w["id"] == workspace)
        action(seat, "focus-workspace", str(index))
        time.sleep(0.5)
    click_word_in(seat, f"{name}-select", card, "Enpass")


def read_exact(connection, size):
    data = b""
    while len(data) < size and (chunk := connection.recv(size - len(data))):
        data += chunk
    return data


def answer_one_request(listener, received):
    """Deny the first request. Availability probes connect without sending data."""
    while not received:
        connection, _ = listener.accept()
        with connection:
            header = read_exact(connection, 4)
            if len(header) < 4:
                continue
            body = json.loads(read_exact(connection, struct.unpack("<I", header)[0]))
            reply = json.dumps({"type": "denied"}).encode()
            connection.sendall(struct.pack("<I", len(reply)) + reply)
            received.append(body)


def check_request(seat, asking, other):
    """Compare the sent window with niri's. The request holds the Browser code: never print it."""
    path = seat.enpass_socket
    # Enpass refuses pairing state in a directory that others can read.
    path.parent.mkdir(parents=True, mode=0o700)
    received = []
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(str(path))
        listener.listen()
        listener.settimeout(60)
        server = threading.Thread(target=answer_one_request, args=(listener, received))
        server.start()
        select_enpass(seat, "request", asking, other)
        server.join()
    path.unlink()
    sent = received[0]["request"].get("browser_window")
    expected = {"title": browser_window(seat, asking)["title"], "last_used": True}
    if received[0]["type"] != "picker_get" or sent != expected:
        raise AssertionError(f"sent {sent}, niri reports {expected}")
    print(f"PASS request names the asking window: {sent}", flush=True)


def check_dialog(seat, name, asking, other):
    select_enpass(seat, name, asking, other)
    wait_for(lambda: windows_of(seat, PASSKEY_APP), f"{name} dialog")
    time.sleep(1)
    seat.screenshot(f"{name}-dialog")
    (dialog,) = windows_of(seat, PASSKEY_APP)
    windows = dialog, browser_window(seat, asking), browser_window(seat, other)
    places = [(w["workspace_id"], window_center(w)) for w in windows]
    report = f"{name}: dialog {places[0]}, asking {places[1]}, other {places[2]}"

    def offset(place):
        return max(abs(a - b) for a, b in zip(places[0][1], place[1]))

    over_asking = places[0][0] == places[1][0] and offset(places[1]) <= 1
    if not over_asking or offset(places[2]) < 100 or not dialog["is_floating"]:
        raise AssertionError(report)
    print(f"PASS {report}", flush=True)
    # Reloading cancels the request, so the next case is still unpaired.
    focus_window(seat, asking)
    seat.key("F5")
    wait_dialog_closed(seat, f"{name}-closed")


def move_to_workspace(seat, window_id, index):
    action(
        seat,
        "move-window-to-workspace",
        "--window-id",
        str(window_id),
        "--focus",
        "false",
        str(index),
    )


def check(seat, enpass, fixture_url, other_url):
    seat.wait_for_window("browser")
    left, right = open_side_by_side(seat)
    load(seat, left, other_url, "Web edit")
    load(seat, right, fixture_url, FIXTURE_TITLE)
    check_request(seat, right, left)

    login = start_vault(seat, enpass)
    unlock_fixture(seat, login)
    wait_text(seat, "unlocked", "No item selected")
    (vault,) = windows_of(seat, VAULT_APP)
    move_to_workspace(seat, vault["id"], 2)
    focus_window(seat, left)

    load(seat, right, fixture_url, FIXTURE_TITLE)
    check_dialog(seat, "different-titles", right, left)

    load(seat, left, fixture_url, FIXTURE_TITLE)
    titles = {browser_window(seat, window)["title"] for window in (left, right)}
    if len(titles) != 1:
        raise AssertionError(f"expected one shared title: {titles}")
    check_dialog(seat, "same-title-right", right, left)
    check_dialog(seat, "same-title-left", left, right)

    # At full width, the asking window's center differs from that of the left window.
    move_to_workspace(seat, right, 3)
    action(seat, "set-window-width", "--id", str(right), "100%")
    time.sleep(0.5)
    check_dialog(seat, "other-workspace", right, left)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/browser")
    parser.add_argument("--enpass", type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error("OUT must be empty")
    out.mkdir(parents=True, exist_ok=True, mode=0o700)
    binary = args.binary.resolve()
    credential = json.loads((RP / "fixture.json").read_text())["credential_id"]
    prepare_browser_desktop(out, binary)
    with (
        serve_fixtures() as server,
        tempfile.TemporaryDirectory(prefix="browser-enpass-home-") as home,
    ):
        prepare_vault(Path(home))
        origin = f"http://localhost:{server.server_port}"
        with Seat([str(binary)], out, scale=1, env={"HOME": home}) as seat:
            check(
                seat,
                args.enpass.resolve(),
                f"{origin}/enpass-abort.html?credential={credential}",
                f"{origin}/web-edit.html",
            )


if __name__ == "__main__":
    main()
