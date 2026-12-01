"""Verify sidebar key-command targets in the private headless seat."""

import argparse
import re
import tomllib
from pathlib import Path

from keys_check import CHORD, PANEL_OPTIONS, clipboard_becomes, sidebar_has
from layout import CONFIG_FILTER, CONFIG_ROW_ACTION, SETTINGS_BUTTON, STYLE
from mouse_check import PANEL_FIXTURE, TREE_CHORDS, run_case
from seat import TARGET, serve_fixtures

TARGET_KEYS = {
    **PANEL_OPTIONS,
    "shortcuts.switch_to_panel_3": "alt-shift-d",
    "shortcuts.move_tabs_to_panel_1": "alt-shift-v",
    "shortcuts.copy_title": "alt-shift-y",
    "shortcuts.copy_url": "alt-shift-u",
    "shortcuts.edit_title": "alt-shift-e",
    "shortcuts.search": "alt-shift-s",
}
MOVE_KEY = {"shortcuts.move_tab_to_active": "alt-shift-v"}
COMMAND_PANELS = PANEL_FIXTURE + '''
[[panel_layout.auxiliary]]
id = 80
kind = "bookmarks"
name = "Reading List"
icon = "books"
color = "blue"
'''


def copy_from_auxiliary_views(check, _):
    seat = check.seat
    check.start("Atlas")
    check.add("Birch")
    seat.key("c", CHORD)
    sidebar_has(check, "named-history-visible", "today", "birch")
    seat.key("y", CHORD)
    clipboard_becomes(check, "history-copy-uses-active-birch", "Birch")
    seat.key("v", CHORD)
    seat.key("a", CHORD)
    check.expect_rows("Atlas", label="history-move-removes-birch-from-source-panel")
    seat.key("b", CHORD)
    check.expect_rows("Birch", label="history-move-places-birch-in-research")
    seat.key("d", CHORD)
    sidebar_has(check, "bookmarks-visible", "other bookmarks")
    seat.key("u", CHORD)
    clipboard_becomes(check, "bookmarks-with-no-selection-copies-active-url",
                      f"{check.base}/sidebar-birch.html")
    seat.key("c", CHORD)
    sidebar_has(check, "history-visible-before-edit", "today")
    seat.key("e", CHORD)
    seat.type("Edited Birch")
    seat.key("Return")
    seat.key("y", CHORD)
    clipboard_becomes(check, "history-edit-saves-title-on-active-tab", "Edited Birch")


def copy_from_filtered_tabs(check, _):
    seat = check.seat
    check.start("Atlas")
    check.add("Birch")
    seat.key("s", CHORD)
    seat.type("atlas")
    check.expect_rows("Atlas", label="filter-hides-active-birch")
    check.page("Birch")
    seat.key("y", CHORD)
    clipboard_becomes(check, "filter-with-no-selection-copies-active-birch", "Birch")
    check.expect_rows("Atlas", label="copy-does-not-clear-filter")
    seat.key("Down", ("alt",))
    seat.key("y", CHORD)
    clipboard_becomes(check, "visible-selection-overrides-active-birch", "Atlas")
    check.page("Birch")


def panel_switch_loaded_only(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("b", CHORD)
    seat.key("space", ("ctrl",))
    check.navigate("Birch")
    seat.key("a", CHORD)
    check.page("Atlas")
    seat.key("b", CHORD)
    check.page("Birch")  # Positive control: the loaded destination tab resumes.
    seat.key("a", CHORD)
    check.page("Atlas")
    log = seat.out / "app.log"
    title_event = re.search(r'Title \{ tab: (\d+), title: "Birch" \}', log.read_text())
    assert title_event, "missing engine title event for the Research tab"
    retired = f"tab {title_event[1]} unloaded: retired WebKit view and presenter target"
    seat.key("u", CHORD)
    check.wait("birch-web-view-unloaded", lambda _: True if retired in log.read_text() else None)
    seat.key("b", CHORD)
    check.expect_rows("Birch", label="research-panel-shown-after-unload")
    check.page("Atlas")  # There is no loaded tab in Research, so the page must not change.


def move_and_parent_in_tree(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("j", CHORD)
    check.navigate("Birch")
    seat.key("a", CHORD)
    check.page("Atlas")
    seat.key("f", CHORD)
    check.expect_rows("Atlas", label="branch-folded-before-move-with-no-selection")
    seat.key("v", CHORD)
    check.expect_rows("Atlas", label="move-with-no-selection-keeps-branch-folded")
    seat.key("g", CHORD)
    check.add("Cedar")
    _, rows = check.expect_rows("Atlas", "Birch", "Cedar", label="separate-move-source")
    check.select("Atlas", rows)
    for _ in rows:
        seat.key("Down", ("alt",))
    seat.key("v", CHORD)
    image, rows = check.expect_rows("Atlas", "Cedar", "Birch", label="selected-tab-moves-under-active")
    check.indent(image, rows, "Cedar", "Atlas", STYLE["INDENT"])


def move_keeps_selected_panel(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("b", CHORD)
    seat.key("space", ("ctrl",))
    check.navigate("Birch")
    check.add("Cedar")
    seat.key("a", CHORD)
    _, rows = check.expect_rows("Atlas", label="main-panel-only-has-atlas")
    check.select("Atlas", rows)
    seat.key("b", CHORD)
    check.expect_rows("Birch", "Cedar", label="shown-panel-differs-from-active-tabs-panel")
    check.page("Atlas")
    seat.key("space", ("alt",))
    check.expect_rows("Birch", "Cedar", label="activate-is-still-scoped-to-shown-tab-panel")
    seat.key("Down", ("alt",))
    seat.key("Down", ("alt",))
    seat.key("v", CHORD)
    check.expect_rows("Cedar", "Birch", label="selected-tab-moves-within-research-not-to-main")
    check.page("Atlas")


def fold_active_descendant_and_edit_first_target(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("j", CHORD)
    check.navigate("Birch")
    check.expect_rows("Atlas", "Birch", label="two-tabs-in-branch")
    seat.key("q", CHORD)
    seat.key("f", CHORD)
    check.expect_rows("Atlas", label="fold-hides-selected-active-child")
    check.page("Atlas")
    seat.key("g", CHORD)
    check.expect_rows("Atlas", "Birch", label="expand-shows-child")
    seat.key("q", CHORD)
    seat.key("e", CHORD)
    seat.type("Edited Atlas")
    seat.key("Return")
    check.expect_rows("Edited Atlas", "Birch", label="enter-edits-only-first-target")


def parent_disabled_in_flat_mode(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("j", CHORD)
    check.navigate("Birch")
    seat.key("a", CHORD)
    check.page("Atlas")
    seat.click(*SETTINGS_BUTTON)
    seat.click(*CONFIG_FILTER)
    seat.type("tabs.tree")
    seat.click(*CONFIG_ROW_ACTION)
    prefs = seat.out / "config/browser/prefs.toml"
    check.wait("tree-disabled", lambda _: tomllib.loads(prefs.read_text()).get("tabs.tree") is False or None)
    def flat_rows(image):
        rows = check.rows(image)
        return rows if {"Atlas", "Birch"}.issubset(rows) else None

    image, rows = check.wait("flat-rows", flat_rows)
    check.indent(image, rows, "Birch", "Atlas", 0)
    check.select("Birch", rows)
    seat.key("a", CHORD)
    seat.key("y", CHORD)
    clipboard_becomes(check, "flat-mode-parent-command-leaves-child-active", "Birch")


CASES = (
    (copy_from_auxiliary_views, TARGET_KEYS),
    (copy_from_filtered_tabs, TARGET_KEYS),
    (panel_switch_loaded_only, {**PANEL_OPTIONS, "shortcuts.unload_all_tabs_in_inact_panels": "alt-shift-u"}),
    (move_and_parent_in_tree, {**TREE_CHORDS, **MOVE_KEY, "tabs.move_new_tab": "end"}),
    (move_keeps_selected_panel, {**PANEL_OPTIONS, **MOVE_KEY,
                                 "tabs.activate_last_on_panel_switch": False, "tabs.move_new_tab": "end"}),
    (fold_active_descendant_and_edit_first_target, {
        **TREE_CHORDS, "shortcuts.select_all": "alt-shift-q", "shortcuts.edit_title": "alt-shift-e",
    }),
    (parent_disabled_in_flat_mode, {**TREE_CHORDS, "shortcuts.copy_title": "alt-shift-y"}),
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--case", choices=[action.__name__ for action, _ in CASES])
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error(f"output directory is not empty: {out}")
    server = serve_fixtures()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    try:
        for action, prefs in CASES:
            if args.case in (None, action.__name__):
                run_case(TARGET / "debug/browser", out / action.__name__, base, action, prefs, COMMAND_PANELS)
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
