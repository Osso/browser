"""Check the bookmark search badge and Ctrl-drop on a private Wayland seat.

Build with cargo build --bin browser --example vpointer.
Run with python scripts/bookmark_copy_count_check.py OUT_DIR [--target-dir CARGO_TARGET_DIR].
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import time

from bookmarks_check import BookmarkChecks, panel_text, snapshot, snapshot_path
from history_check import click_word, word_point
from layout import (
    BOOKMARK_ROWS, ROOT, SIDEBAR_SEARCH_CLICK, SIDEBAR_SEARCH_RESULTS, panel_nav_count_box,
    panel_nav_slot,
)
from search_check import panel_text as search_panel_text, press_search
from sidebar_check import digit
import seat as private_seat

PREFS = '''"sidebar.nav_counts" = true
"sidebar.nav_layout" = "panels"
"sidebar.hide_empty_panels" = false
"sidebar.subpanel_bookmarks" = false
"sidebar.subpanel_history" = false
"sidebar.subpanel_recently_closed" = false

[panel_layout]
next_id = 83

[[panel_layout.panels]]
id = 0
name = "Tabs"

[[panel_layout.auxiliary]]
id = 81
kind = "bookmarks"
name = "North"
icon = "books"
color = "toolbar"
root = 4

[[panel_layout.auxiliary]]
id = 82
kind = "bookmarks"
name = "South"
icon = "books"
color = "toolbar"
root = 5
'''


def seed_profile(out):
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True)
    prefs.write_text(PREFS)
    store = out / "data/browser/bookmarks.json"
    store.parent.mkdir(parents=True)
    entries = [
        (1, None, 0, "Bookmarks Toolbar", None),
        (2, None, 1, "Bookmarks Menu", None),
        (3, None, 2, "Other Bookmarks", None),
        (4, 3, 0, "North archive", None),
        (5, 3, 1, "South archive", None),
        (6, 4, 0, "Orchid folder", None),
        (7, 6, 0, "Orchid guide", "guide"),
        (8, 6, 1, "Cedar detail", "cedar"),
        (9, 4, 1, "Orchid link", "direct"),
        (10, 4, 2, "Destination", None),
        (11, 10, 0, "Anchor link", "anchor"),
        (12, 5, 0, "Southern page", "south"),
        (13, 5, 1, "Southern map", "map"),
    ]
    nodes = [dict(id=id, parent=parent, index=index, title=title, added=id if parent else 0,
                  kind="folder" if url is None else "bookmark",
                  url=None if url is None else f"https://example.test/{url}")
             for id, parent, index, title, url in entries]
    store.write_text(json.dumps(dict(next_id=14, nodes=nodes)))


def badge_with_rows(active, observe):
    def check(image):
        badges = [digit(image, panel_nav_count_box(index, 3)) for index in (1, 2)]
        visible, text = observe(image)
        return badges == [active, "2"] and visible, f"badges={badges}; {text}"
    return check


def check_count(checks, seat):
    unfiltered = badge_with_rows("4", panel_text("orchid folder", "orchid link", "destination"))
    checks.check(seat, "named bookmark panels show unfiltered totals", unfiltered,
                 action=lambda: seat.click(*panel_nav_slot(1, 3)), timeout=25)
    hidden = badge_with_rows("2", search_panel_text(
        ("orchid folder", "orchid guide", "orchid link"), ("cedar detail",)))
    collapsed = checks.check(seat, "two direct results before showing the whole matched folder", hidden,
                             action=lambda: press_search(seat, "Orchid"))
    shown = badge_with_rows("2", search_panel_text(
        ("orchid folder", "orchid link", "orchid guide", "cedar detail")))
    checks.check(seat, "opening the folder reveals its nonmatching child without changing the badge", shown,
                 action=lambda: click_word(seat, collapsed, SIDEBAR_SEARCH_RESULTS, "folder"))
    def clear_matches():
        seat.click(*SIDEBAR_SEARCH_CLICK)
        seat.key("a", ("ctrl",))
        seat.type("unfindable")

    no_matches = badge_with_rows("", search_panel_text(
        (), ("orchid folder", "orchid link", "orchid guide", "cedar detail")))
    checks.check(seat, "zero matches hide only the active badge", no_matches, action=clear_matches)
    return checks.check(seat, "clearing search restores the total", unfiltered,
                        action=lambda: seat.key("Escape"))


def ctrl_drop(seat, start, end):
    seat.move(*start)
    seat._pointer("down left")
    for step in range(1, 11):
        seat.move(*(a + (b - a) * step // 10 for a, b in zip(start, end)))
        time.sleep(0.02)
    with ThreadPoolExecutor(max_workers=1) as pool:
        held = pool.submit(seat.run, "wtype", "-M", "ctrl", "-s", "750", "-m", "ctrl")
        time.sleep(0.25)
        seat._pointer("up left")
        held.result()


def children(rows, parent):
    return sorted((row for row in rows if row["parent"] == parent), key=lambda row: row["index"])


def check_copy(checks, seat, image):
    originals = {row["id"]: row for row in snapshot(seat)}
    dest = word_point(image, BOOKMARK_ROWS, "Destination")
    folder = word_point(image, BOOKMARK_ROWS, "folder")
    link = word_point(image, BOOKMARK_ROWS, "link")

    def copied(expected_children):
        def observe(_):
            rows = snapshot(seat)
            current = {row["id"]: row for row in rows}
            unchanged = all(current.get(id) == original for id, original in originals.items())
            target_children = children(rows, 10)
            titles = [row["title"] for row in target_children]
            new_rows = [row for row in rows if row["id"] not in originals]
            subtree = children(rows, target_children[1]["id"]) if len(target_children) > 1 else []
            descendants = [row["title"] for row in subtree]
            distinct = len(current) == len(rows) and len(new_rows) == len(expected_children) + 1
            ok = (unchanged and distinct and titles == expected_children
                  and descendants == ["Orchid guide", "Cedar detail"])
            return ok, f"originals unchanged={unchanged}; next rows={new_rows}"
        return observe

    checks.check(seat, "Ctrl-drop keeps the original folder and copies its ordered children",
                 copied(["Anchor link", "Orchid folder"]), action=lambda: ctrl_drop(seat, folder, dest))
    checks.check(seat, "Ctrl-drop copies a single link after the folder without moving the original",
                 copied(["Anchor link", "Orchid folder", "Orchid link"]), action=lambda: ctrl_drop(seat, link, dest))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--target-dir", type=Path, default=Path(os.getenv("CARGO_TARGET_DIR", ROOT / "target")))
    args = parser.parse_args()
    out = args.out.resolve()
    if (out / "config").exists() or (out / "data").exists():
        parser.error("OUT_DIR must have no existing browser profile")
    target = args.target_dir.resolve() / "debug"
    private_seat.VPOINTER = target / "examples/vpointer"
    seed_profile(out)
    checks = BookmarkChecks()
    try:
        app = [str(target / "browser")]
        with private_seat.Seat(app, out, scale=1.0) as seat:
            seat.wait_for_window("browser")
            image = check_count(checks, seat)
            check_copy(checks, seat, image)
        saved = snapshot_path(seat).read_bytes()
        with private_seat.Seat(app, out, scale=1.0) as seat:
            seat.wait_for_window("browser")
            after_restart = badge_with_rows("7", panel_text("orchid folder", "orchid link", "destination"))

            def restored(image):
                visible, detail = after_restart(image)
                unchanged = snapshot_path(seat).read_bytes() == saved
                return visible and unchanged, f"snapshot unchanged={unchanged}; {detail}"

            checks.check(seat, "copied rows are counted after restart with the same snapshot", restored,
                         action=lambda: seat.click(*panel_nav_slot(1, 3)))
    finally:
        (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    print(f"{len(checks.results)}/{len(checks.results)} passed")


if __name__ == "__main__":
    main()
