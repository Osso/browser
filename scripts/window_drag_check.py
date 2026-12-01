"""Exercise same-process drag and drop with two visible headless Wayland windows."""

import json
import os
from pathlib import Path
import sys
from threading import Thread
import time

import seat
from layout import (BOOKMARK_ROWS, BOOKMARKS_BUTTON, DOCUMENT_CROP, FIRST_TAB_ROW,
                    SCREEN_WIDTH, SIDEBAR_WIDTH, TAB_LIST_TOP, TAB_PITCH)
from sidebar_check import require
from tab_menu_check import CONTAINER_PROFILE, CTRL, DocumentServer
from windows_check import PREFS, dimensions, expect_exit, find_text, focus, run_seat, wait_for
from private_windows_check import window_id

HALF = SCREEN_WIDTH // 2


def sidebar_text(probe, label, offset=0, bounds=BOOKMARK_ROWS):
    x, y, w, h = dimensions(bounds)
    region = (x + offset, y, w, h)
    return probe.wait(f"{label.replace(' ', '-')}-{offset}", lambda image: find_text(image, label, region))


def display_both(probe, first, second):
    for window in (first, second):
        focus(probe.seat, window)
        probe.seat.run("niri", "msg", "action", "set-column-width", "50%")
    probe.seat.run("niri", "msg", "action", "center-visible-columns")


def drag(probe, source, destination, pause=0.0):
    sx, sy = source
    probe.seat.move(sx, sy)
    probe.seat._pointer("down left")
    probe.seat.move(sx + 16, sy)
    time.sleep(pause)
    dx, dy = destination
    for step in range(1, 11):
        probe.seat.move(sx + (dx - sx) * step // 10, sy + (dy - sy) * step // 10)
        time.sleep(.03)
    probe.seat._pointer("up left")


def tab_pairs(probe):
    source = window_id(probe, "Atlas")
    probe.seat.key("n", CTRL)
    target = window_id(probe, "New Tab")
    probe.navigate("Birch")
    display_both(probe, source, target)
    sidebar_text(probe, "Atlas")
    sidebar_text(probe, "Birch", HALF)
    return source, target


def check_tabs(probe, profile, moving):
    source, target = tab_pairs(probe)
    start = sidebar_text(probe, "Atlas")
    x = HALF + SIDEBAR_WIDTH // 2
    y = TAB_LIST_TOP + TAB_PITCH * 3
    drag(probe, start, (x, y))
    sidebar_text(probe, "Atlas", HALF)
    sidebar_text(probe, "Cedar", HALF)
    if moving:
        sidebar_text(probe, "Delta", 0)
        probe.wait("source-no-atlas", lambda image: True if not find_text(image, "Atlas", dimensions(BOOKMARK_ROWS)) else None)
    else:
        sidebar_text(probe, "Atlas", 0)
        sidebar_text(probe, "Cedar", 0)
        px, py, _, ph = DOCUMENT_CROP
        probe.wait("copied-atlas-new-document", lambda image: find_text(image, "Load 2", (px + HALF, py, HALF - px, ph)))
    focus(probe.seat, target)
    probe.seat.key("q", ("ctrl", "shift"))
    expect_exit(probe)
    snapshots = json.loads((profile / "data/browser/session.json").read_text())["windows"]
    destination = next(window for window in snapshots if any(tab["title"] == "Birch" for tab in window["tabs"]))
    atlas = next(tab for tab in destination["tabs"] if tab["title"] == "Atlas")
    cedar = next(tab for tab in destination["tabs"] if tab["title"] == "Cedar")
    require(cedar["parent"] == atlas["id"], "the Cedar tab lost its parent")
    for row in (atlas, cedar):
        require(row["url"] == probe.server.url(row["title"]), f"bad tab URL: {row}")
        require(row["container"] == "work", f"bad tab container: {row}")
    require(probe.server.count("Atlas") == (1 if moving else 2), "move reloaded the source or copy did not open")
    return source


def seed_tabs(profile, server):
    path = profile / "data/browser/session.json"
    path.parent.mkdir(parents=True)
    tabs = [dict(id=id, panel="tabs", title=title, url=server.url(title), container="work")
            for id, title in enumerate(("Atlas", "Cedar", "Delta"), 10)]
    tabs[1]["parent"] = 10
    path.write_text(json.dumps({"windows": [{"active_panel": "tabs", "active_tab": 10,
        "panels": [{"id": "tabs", "active_tab": 10}], "tabs": tabs}]}))


def check_bookmarks(probe, profile, moving):
    probe.navigate("Birch")
    source = window_id(probe, "Birch")
    probe.seat.key("d", CTRL)
    probe.seat.key("n", CTRL)
    target = window_id(probe, "New Tab")
    display_both(probe, source, target)
    for offset in (0, HALF):
        probe.seat.click(BOOKMARKS_BUTTON[0] + offset, BOOKMARKS_BUTTON[1])
        sidebar_text(probe, "Birch", offset)
    start = sidebar_text(probe, "Birch")
    destination = sidebar_text(probe, "Bookmarks Toolbar", HALF)
    drag(probe, start, destination)
    path = profile / "data/browser/bookmarks.json"

    def check_store():
        nodes = json.loads(path.read_text())["nodes"]
        toolbar = next(node for node in nodes if node["title"] == "Bookmarks Toolbar")
        links = [node for node in nodes if node.get("url") == probe.server.url("Birch")]
        in_toolbar = sum(node["parent"] == toolbar["id"] for node in links)
        return links if len(links) == (1 if moving else 2) and in_toolbar == 1 else None

    wait_for("bookmark was not copied or moved to the destination folder", check_store)
    probe.seat.key("q", ("ctrl", "shift"))
    expect_exit(probe)


def check_tear_off(probe, mode):
    source, target = tab_pairs(probe)
    drag(probe, sidebar_text(probe, "Atlas"), (HALF + SIDEBAR_WIDTH + 170, 430), pause=.45)
    if mode == "win":
        reopened = window_id(probe, "Atlas")
        wait_for("drag did not create a new window", lambda: window_id(probe, "Atlas") != source or None)
        require(reopened != target, "a page is not an existing-window drop target")
    else:
        time.sleep(.4)
        require(window_id(probe, "Atlas") == source, "data mode tore off the tab")
    probe.seat.key("q", ("ctrl", "shift"))
    expect_exit(probe)


def main():
    output = Path(sys.argv[1]).resolve()
    cases = set(sys.argv[2:])
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "debug"
    seat.VPOINTER = target / "examples/vpointer"
    for case in ("tabs-copy", "tabs-move", "bookmarks-copy", "bookmarks-move", "outside-win", "outside-data"):
        if cases and case not in cases:
            continue
        moving = case.endswith("move")
        mode = case.removeprefix("outside-")
        profile = output / case
        config = profile / "config/browser"
        config.mkdir(parents=True, exist_ok=True)
        values = (f'"tabs.dnd_move_tabs" = {str(moving).lower()}\n'
                  f'"bookmarks.dnd_move_bookmarks" = {str(moving).lower()}\n'
                  f'"tabs.dnd_outside" = "{mode if case.startswith("outside") else "win"}"\n')
        (config / "prefs.toml").write_text(PREFS + values)
        (config / "containers.toml").write_text(CONTAINER_PROFILE)
        with DocumentServer() as server:
            Thread(target=server.serve_forever, daemon=True).start()
            try:
                if not case.startswith("bookmarks"):
                    seed_tabs(profile, server)
                if case.startswith("tabs"):
                    check = lambda probe: check_tabs(probe, profile, moving)
                elif case.startswith("bookmarks"):
                    check = lambda probe: check_bookmarks(probe, profile, moving)
                else:
                    check = lambda probe: check_tear_off(probe, mode)
                run_seat(target / "browser", profile, server, profile, check)
            finally:
                server.shutdown()
        print(f"PASS: {case}", flush=True)


if __name__ == "__main__":
    main()
