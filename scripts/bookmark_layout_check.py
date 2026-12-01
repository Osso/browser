"""Verify both bookmark menu kinds in the shared visual editor on the private seat."""

import argparse
import json
import os
from pathlib import Path
import tomllib

from bookmarks_check import BookmarkChecks, bookmark_popup, panel_text, point_for, popup_text
from layout import BOOKMARK_ROWS, BOOKMARKS_BUTTON, PAGE_MIDDLE, ROOT, SCREEN_HEIGHT, SIDEBAR_WIDTH, seat_px
from seat import Seat
from tab_menu_check import text_positions


BOOKMARK_ACTIONS = [
    "edit_layout", "edit", "delete", "open_panel", "open_window", "open_private", "new_panel", "open_container",
    "name_asc", "name_desc", "url_asc", "url_desc", "time_asc", "time_desc", "create_bookmark", "create_folder",
    "create_separator", "as_bookmarks", "as_tabs", "collapse", "copy_urls", "copy_titles", "move",
]
PANEL_ACTIONS = [
    "edit_layout", "collapse", "switch_view", "convert_tabs", "choose_root", "all_folders", "auto_convert", "unload", "settings", "hide", "remove",
]
RESTORE_AREA = (SIDEBAR_WIDTH + seat_px(12), SCREEN_HEIGHT - seat_px(105), seat_px(480), seat_px(55))
SAVE_AREA = (SIDEBAR_WIDTH + seat_px(22), SCREEN_HEIGHT - seat_px(47), seat_px(86), seat_px(27))


def seed_profile(profile):
    root = profile / "data/browser"
    root.mkdir(parents=True)
    nodes = [
        {"id": ident, "kind": "folder", "title": title, "index": ident - 1, "added": 0, "parent": None, "url": None}
        for ident, title in enumerate(["Bookmarks Toolbar", "Bookmarks Menu", "Other Bookmarks"], 1)
    ]
    nodes.append({"id": 4, "kind": "bookmark", "title": "Research page", "parent": 3, "url": "https://example.test/research", "added": 1, "index": 0})
    (root / "bookmarks.json").write_text(json.dumps({"next_id": 5, "nodes": nodes}))
    prefs = profile / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True)
    prefs.write_text("".join(
        f'{json.dumps(key)} = {json.dumps(json.dumps(layout))}\n'
        for key, layout in [("menu.bookmark_layout", BOOKMARK_ACTIONS), ("menu.bookmark_panel_layout", PANEL_ACTIONS)]
    ))
    return prefs


def click_page_text(checks, seat, label, bounds, *, psm=6):
    def locate(image):
        return text_positions(image, label, bounds, psm=psm)

    def visible(expected):
        def observe(image):
            positions = locate(image)
            return bool(positions) == expected, repr(positions)
        return observe

    image = checks.check(seat, f"shared editor shows {label}", visible(True))
    seat.click(*locate(image)[0])
    if label.startswith("Restore "):
        checks.check(seat, f"{label} leaves the disabled action list", visible(False))


def save_layout(checks, seat, prefs, key, original, required):
    def saved(_):
        value = tomllib.loads(prefs.read_text()).get(key, "[]")
        ids = json.loads(value)
        added = [item for item in ids if item in required]
        retained = [item for item in ids if item not in required]
        return sorted(added) == sorted(required) and retained == original, value

    click_page_text(checks, seat, "Save layout", SAVE_AREA, psm=7)
    checks.check(seat, f"{key} persists exactly the restored actions", saved)


def open_editor(checks, seat, anchor):
    bounds = bookmark_popup(anchor)
    checks.check(seat, "bookmark context menu links to Edit menu layout",
                 popup_text(bounds, "edit menu layout"), action=lambda: seat.click(*anchor, button="right"))
    seat.move(*PAGE_MIDDLE)
    seat.key("Down", ("alt",))
    seat.key("space", ("alt",))


def install_bookmark_actions(checks, seat, prefs):
    shown = checks.check(seat, "bookmark fixture is visible", panel_text("research page"),
                         action=lambda: seat.click(*BOOKMARKS_BUTTON))
    anchor = point_for(seat, shown, BOOKMARK_ROWS, "Research")
    open_editor(checks, seat, anchor)
    click_page_text(checks, seat, "Restore copy templates", RESTORE_AREA)
    click_page_text(checks, seat, "Restore paste", RESTORE_AREA)
    click_page_text(checks, seat, "Restore new tab", RESTORE_AREA)
    save_layout(checks, seat, prefs, "menu.bookmark_layout", BOOKMARK_ACTIONS, ["copy_templates", "paste", "new_tab"])


def install_bookmark_panel_actions(checks, seat, prefs):
    anchor = (SIDEBAR_WIDTH // 2, SCREEN_HEIGHT // 2)
    open_editor(checks, seat, anchor)
    click_page_text(checks, seat, "Restore sidebar settings", RESTORE_AREA)
    click_page_text(checks, seat, "Restore paste", RESTORE_AREA)
    save_layout(checks, seat, prefs, "menu.bookmark_panel_layout", PANEL_ACTIONS, ["sidebar_settings", "paste"])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    prefs = seed_profile(out)
    checks = BookmarkChecks()
    try:
        with Seat([str(target / "debug/browser")], out, scale=1.0) as seat:
            seat.wait_for_window("browser")
            install_bookmark_actions(checks, seat, prefs)
            install_bookmark_panel_actions(checks, seat, prefs)
    finally:
        (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    print(f"{len(checks.results)}/{len(checks.results)} passed")


if __name__ == "__main__":
    main()
