"""Exercise command and mouse edge cases in the private headless seat."""

import argparse
import json
from pathlib import Path

from command_targets_check import (
    COMMAND_PANELS,
    TARGET_KEYS,
    session_window,
    tab_state,
    wait_for_tab_state,
)
from keys_check import CHORD, SIDEBAR, clipboard_becomes, sidebar_has
from mouse_check import run_case
from seat import TARGET, serve_fixtures
from sidebar_check import words

GROUP_COLORS = {"Atlas": 0x882244, "Birch": 0x114488, "Cedar": 0x338844, "Delta": 0x663399}


def write_profile_data(out, name, value):
    folder = out / "data/browser"
    folder.mkdir(parents=True, exist_ok=True)
    (folder / name).write_text(json.dumps(value))


def seed_color_tree(out, base):
    color_tree = ((40, None, "Atlas"), (41, 40, "Birch"), (42, 40, "Cedar"), (43, 42, "Delta"))
    tabs = [{"id": id, "parent": parent, "panel": "tabs", "title": title, "color": GROUP_COLORS[title],
             "url": f"{base}/sidebar-{title.lower()}.html", "pinned": False, "folded": False}
            for id, parent, title in color_tree]
    window = {"active_panel": "tabs", "active_tab": 42, "panels": [], "tabs": tabs}
    write_profile_data(out, "session.json", {"windows": [window]})


def seed_links(out, base):
    roots = ("Bookmarks Toolbar", "Bookmarks Menu", "Other Bookmarks")
    nodes = [{"id": index + 1, "kind": "folder", "title": title, "parent": None,
              "url": None, "index": index, "added": 0} for index, title in enumerate(roots)]
    for index, title in enumerate(("Cedar", "Maple")):
        nodes.append({"id": 10 + index, "kind": "bookmark", "title": f"{title} link", "parent": 3,
                      "url": f"{base}/sidebar-{title.lower()}.html", "index": index, "added": 1})
    write_profile_data(out, "bookmarks.json", {"next_id": 12, "nodes": nodes})


def sidebar_row(check, title):
    def find(image):
        entries = words(image, SIDEBAR, factor=3, psm=6)
        check.observe(image, sidebar_words=entries)
        return next(((x, y) for word, x, y in entries if word.casefold() == title.casefold()), None)

    _, point = check.wait(f"find-{title}", find)
    return point


def wait_for_tab_order(check, expected):
    def current_order(_):
        urls = [Path(tab["url"]).stem for tab in session_window(check)["tabs"] if not tab["pinned"]]
        return urls if urls == expected else None

    check.wait(f"unpinned-order-{len(expected)}", current_order)


def mouse_after_pinned_active_appends_to_panel(check, _):
    seat = check.seat
    check.start("Atlas")
    check.add("Birch")
    _, rows = check.expect_rows("Birch", "Atlas")
    check.select("Atlas", rows)
    seat.key("p", CHORD)
    wait_for_tab_state(check, "active-atlas-pinned", "Atlas", pinned=True)
    seat.key("c", CHORD)
    seat.click(*sidebar_row(check, "Atlas"))
    wait_for_tab_order(check, ["sidebar-birch", "sidebar-atlas"])
    seat.click(*sidebar_row(check, "Birch"), button="middle")
    wait_for_tab_order(check, ["sidebar-birch", "sidebar-atlas", "sidebar-birch"])
    seat.key("d", CHORD)
    seat.click(*sidebar_row(check, "Cedar"))
    wait_for_tab_order(check, ["sidebar-birch", "sidebar-atlas", "sidebar-birch", "sidebar-cedar"])
    seat.click(*sidebar_row(check, "Maple"), button="middle")
    wait_for_tab_order(check, ["sidebar-birch", "sidebar-atlas", "sidebar-birch", "sidebar-cedar", "sidebar-maple"])
    check.page("Atlas")


def auxiliary_selection_blocks_parent_shortcut(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("j", CHORD)
    check.navigate("Birch")
    seat.key("c", CHORD)
    sidebar_has(check, "history-ready", "today", "birch")
    seat.key("Down", ("alt",))
    seat.key("h", CHORD)
    seat.key("y", CHORD)
    clipboard_becomes(check, "history-selection-keeps-child-active", "Birch")
    seat.key("d", CHORD)
    sidebar_has(check, "bookmarks-ready", "cedar link")
    seat.key("Down", ("alt",))
    seat.key("h", CHORD)
    seat.key("y", CHORD)
    clipboard_becomes(check, "bookmark-selection-survives-parent-shortcut", "Cedar link")
    check.page("Birch")
    seat.key("h", CHORD)  # Copy reset the selection, so the active tab is now eligible.
    check.page("Atlas")


def global_pin_unpins_into_first_panel_from_history(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("b", CHORD)
    seat.key("space", ("ctrl",))
    check.navigate("Birch")
    seat.key("p", CHORD)
    wait_for_tab_state(check, "research-pin", "Birch", pinned=True)
    seat.key("c", CHORD)
    sidebar_has(check, "history-retains-research-as-last-tab-panel", "today", "birch")
    seat.key("z", CHORD)

    wait_for_tab_state(check, "global-pin-unpinned-into-first-tab-panel", "Birch", panel="tabs", pinned=False)


def inherit_color_when_indenting_and_outdenting(check, _):
    seat = check.seat
    check.page("Cedar")

    def branch_color(parent):
        def verify(_):
            root, child, opener = (tab_state(check, title) for title in ("Cedar", "Delta", parent))
            if not (root and child and opener):
                return None
            expected = GROUP_COLORS[parent]
            links = root["parent"] == opener["id"] and child["parent"] == root["id"]
            return expected if links and (root["color"], child["color"]) == (expected, expected) else None
        return verify

    seat.key("i", CHORD)
    check.wait("indent-recolors-existing-custom-colors", branch_color("Birch"))
    seat.key("o", CHORD)
    check.wait("outdent-recolors-existing-custom-colors", branch_color("Atlas"))


PIN = {"shortcuts.pin_tabs": "alt-shift-p"}
CASES = (
    (mouse_after_pinned_active_appends_to_panel, {
        **TARGET_KEYS, **PIN, "tabs.move_new_tab": "start",
        "mouse.bookmarksLeftClickAction": "open_in_new", "mouse.bookmarksLeftClickPos": "after",
        "mouse.bookmarksMidClickPos": "after", "history.left_click_action": "open_in_new",
        "history.left_click_position": "after", "history.middle_click_position": "after",
    }, seed_links),
    (auxiliary_selection_blocks_parent_shortcut, {
        **TARGET_KEYS, "shortcuts.new_tab_as_first_child": "alt-shift-j",
        "shortcuts.switch_to_parent_tab": "alt-shift-h",
    }, seed_links),
    (global_pin_unpins_into_first_panel_from_history, {
        **TARGET_KEYS, **PIN, "shortcuts.move_tabs_down": "alt-shift-z",
    }, None),
    (inherit_color_when_indenting_and_outdenting, {
        "shortcuts.tabs_indent": "alt-shift-i", "shortcuts.tabs_outdent": "alt-shift-o",
    }, seed_color_tree),
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--case", choices=[action.__name__ for action, _, _ in CASES])
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error(f"output directory is not empty: {out}")
    server = serve_fixtures()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    try:
        for action, prefs, seed in CASES:
            if args.case not in (None, action.__name__):
                continue
            folder = out / action.__name__
            if seed:
                seed(folder, base)
            run_case(TARGET / "debug/browser", folder, base, action, prefs, COMMAND_PANELS)
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
