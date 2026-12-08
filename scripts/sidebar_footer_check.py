"""Exercise the default sidebar footer in an isolated 1280x720 Wayland seat."""

import argparse
import json
import os
from pathlib import Path
import sys

from history_check import Checks, navigate, url, word_point
from layout import (
    BOOKMARK_ROWS, BOOKMARKS_BUTTON, BOTTOM_HISTORY, BOTTOM_RECENT, FOOTER_TOP,
    PANEL_TABS, ROOT, SCREEN_HEIGHT, SIDEBAR_WIDTH, bookmark_popup,
)
from search_check import keyed_bookmarks_profile, panel_text
from seat import Seat, serve_fixtures

HISTORY_OVERLAY = (0, SCREEN_HEIGHT // 4, SIDEBAR_WIDTH, FOOTER_TOP)
RECENT_OVERLAY = (0, SCREEN_HEIGHT - 180, SIDEBAR_WIDTH, FOOTER_TOP)
SIDEBAR = (0, BOOKMARK_ROWS[1], SIDEBAR_WIDTH, FOOTER_TOP)
ALT_SHIFT = ("alt", "shift")


def click(seat, point, button="left"):
    return lambda: seat.click(*point, button=button)


def check_linked_launcher(checks, seat):
    linked = panel_text(("cold folder", "arctic orchid"), ("pacific orchid",), BOOKMARK_ROWS)
    named = panel_text(("pacific orchid",), ("arctic orchid",), BOOKMARK_ROWS)
    checks.check(seat, "named bookmark panel remains reachable", named,
                 action=lambda: seat.key("y", ALT_SHIFT))
    checks.check(seat, "rightmost footer control opens the linked Bookmarks root", linked,
                 action=click(seat, BOOKMARKS_BUTTON))
    checks.check(seat, "re-click leaves the linked Bookmarks root open", linked,
                 action=click(seat, BOOKMARKS_BUTTON))
    menu = bookmark_popup(BOOKMARKS_BUTTON)
    checks.check(seat, "right click opens the bookmark panel menu",
                 panel_text(("collapse all folders",), (), menu),
                 action=click(seat, BOOKMARKS_BUTTON, "right"))
    seat.key("Escape")
    checks.check(seat, "default middle click leaves Bookmarks and its root open", linked,
                 action=click(seat, BOOKMARKS_BUTTON, "middle"))


def check_overlays(checks, seat):
    history_only = panel_text(("history", "cedar meadow"), ("recently closed",), HISTORY_OVERLAY)
    recent_only = panel_text(("recently closed", "birch grove"), ("history",), RECENT_OVERLAY)
    checks.check(seat, "middle footer control opens History from Bookmarks", history_only,
                 action=click(seat, BOTTOM_HISTORY))
    checks.check(seat, "left footer control replaces History with Recently closed", recent_only,
                 action=click(seat, BOTTOM_RECENT))
    checks.check(seat, "History replaces Recently closed", history_only,
                 action=click(seat, BOTTOM_HISTORY))
    checks.check(seat, "History re-click returns to Tabs without either overlay",
                 panel_text(("cedar meadow",), ("history", "recently closed", "arctic orchid"), SIDEBAR),
                 action=click(seat, BOTTOM_HISTORY))


def check_bookmark_drag(checks, seat, store, cedar):
    image = seat.screenshot("drag-source")
    start = word_point(image, BOOKMARK_ROWS, "Cedar")
    seat.move(*start)
    seat._pointer("down left")
    seat.move(start[0] + 12, start[1])
    seat.move(*BOOKMARKS_BUTTON)
    try:
        checks.check(seat, "holding a drag over the footer opens linked Bookmarks",
                     panel_text(("arctic orchid",), (), BOOKMARK_ROWS))
    finally:
        seat._pointer("up left")

    def saved_to_linked_root(_image):
        nodes = json.loads(store.read_text())["nodes"]
        matches = [node["parent"] for node in nodes if node["url"] == cedar]
        return matches == [4], matches

    checks.check(seat, "dropping a tab on Bookmarks saves it in the linked folder", saved_to_linked_root)


def check_private_footer(checks, seat):
    seat.key("p", ("ctrl", "shift"))
    checks.check(seat, "private browsing window opens",
                 panel_text(("private browsing",), (), (SIDEBAR_WIDTH, 0, SIDEBAR_WIDTH + 400, 116)))
    checks.check(seat, "private footer keeps Recently closed in the left slot",
                 panel_text(("recently closed", "no closed tabs"), (), RECENT_OVERLAY),
                 action=click(seat, BOTTOM_RECENT))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    out = parser.parse_args().out.resolve()
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "debug"
    server = serve_fixtures()
    base = f"http://127.0.0.1:{server.server_port}"
    keyed_bookmarks_profile(out, base)
    checks = Checks()
    try:
        with Seat([str(target / "browser")], out) as seat:
            checks.check(seat, "fresh browser shows Tabs", panel_text(("new tab",), (), BOOKMARK_ROWS))
            birch, cedar = url(base, "birch"), url(base, "cedar")
            checks.check(seat, "Birch loads before closing its tab",
                         panel_text(("birch grove",), (), BOOKMARK_ROWS),
                         action=lambda: navigate(seat, birch))
            seat.key("t", ("ctrl",))
            checks.check(seat, "Cedar loads in a second tab", panel_text(("cedar meadow",), (), BOOKMARK_ROWS),
                         action=lambda: navigate(seat, cedar))
            birch_row = word_point(seat.screenshot("birch-tab"), BOOKMARK_ROWS, "Birch")
            seat.click(*birch_row, button="middle")
            check_linked_launcher(checks, seat)
            check_overlays(checks, seat)
            check_bookmark_drag(checks, seat, out / "data/browser/bookmarks.json", cedar)
            seat.click(*PANEL_TABS)
            check_private_footer(checks, seat)
    finally:
        server.shutdown()
        (out / "observations.json").write_text(json.dumps(checks.results, indent=2) + "\n")
    return int(not all(result["ok"] for result in checks.results))


if __name__ == "__main__":
    sys.exit(main())
