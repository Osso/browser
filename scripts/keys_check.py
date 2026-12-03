"""Check sidebar shortcut scopes in the private headless seat.

Run from scripts/: python keys_check.py OUT after building bins and examples.
"""

import argparse
from pathlib import Path
from threading import Thread

from config_check import region_text
from layout import (
    BOOKMARKS_WITH_TOP_HISTORY,
    PAGE_MIDDLE,
    SCREEN_HEIGHT,
    SIDEBAR_EMPTY,
    SIDEBAR_TOP,
    SIDEBAR_WIDTH,
    TOP_HISTORY_BUTTON,
    TOP_HISTORY_NAV_LAYOUT,
    bookmark_popup,
)
from mouse_check import PANEL_FIXTURE, double_click, run_case
from recent_check import paging_fixture
from seat import TARGET, serve_fixtures
from sidebar_check import require
from windows_check import (
    PREFS as WINDOW_PREFS,
)
from windows_check import (
    DocumentServer,
    expect_windows,
    expected_title,
    focus,
    open_destination_picker,
)
from windows_check import (
    run_seat as run_window_seat,
)

ALT = ("alt",)
CHORD = ("alt", "shift")
SIDEBAR = (0, SIDEBAR_TOP, SIDEBAR_WIDTH, SCREEN_HEIGHT - SIDEBAR_TOP)
THREE_TAB_PANELS = PANEL_FIXTURE.replace(
    '[[panel_layout.panels]]\nid = 42',
    '[[panel_layout.panels]]\nid = 21\nname = "Queue"\n\n[[panel_layout.panels]]\nid = 42',
)
PANEL_OPTIONS = {
    "sidebar.nav_inline": False,
    "sidebar.subpanel_bookmarks": False,
    "sidebar.subpanel_history": False,
    "shortcuts.switch_to_panel_0": "alt-shift-a",
    "shortcuts.switch_to_panel_1": "alt-shift-b",
    "shortcuts.switch_to_panel_2": "alt-shift-c",
    "shortcuts.open_panel_config": "alt-shift-i",
}


def sidebar_has(check, label, *terms, absent=(), bounds=SIDEBAR):
    def observe(image):
        text = region_text(image, bounds)
        check.observe(image, sidebar=text)
        present = all(term in text for term in terms)
        return text if present and not any(term in text for term in absent) else None

    return check.wait(label, observe)


def close_scopes(check, _):
    seat = check.seat
    check.start("Atlas")
    check.add("Birch")
    check.add("Cedar")
    marks = ("Atlas", "Birch", "Cedar")
    _, rows = check.wait("three-close-targets", lambda image: list_if_present(check, image, marks))
    order = sorted(rows, key=lambda title: rows[title][1])
    active = order[1]
    check.select(active, rows)
    seat.key("c", CHORD)
    sidebar_has(check, "close-command-starts-on-history", "today")
    for chord in ("u", "d", "o"):
        seat.key(chord, CHORD)
    seat.key("a", CHORD)
    check.expect_rows(*order, label="auxiliary-view-does-not-close-any-tab")
    check.page(active)
    seat.key("o", CHORD)
    check.expect_rows(active, label="close-other-closes-the-two-regular-neighbors")


def list_if_present(check, image, titles):
    rows = check.rows(image)
    return rows if set(rows) == set(titles) else None


def panel_navigation(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("period", ALT)
    seat.key("space", ("ctrl",))
    check.navigate("Birch")
    seat.key("f", CHORD)
    check.page("Atlas")
    seat.key("period", ALT)
    check.page("Birch")
    seat.key("period", ALT)
    sidebar_has(check, "next-panel-reveals-hidden-history-picker", "field notes")
    seat.key("comma", ALT)
    check.expect_rows("Birch", label="previous-panel-returns-from-hidden-history")
    seat.key("n", CHORD)
    sidebar_has(check, "next-navigation-selection-reveals-hidden-picker", "field notes")
    check.page("Birch")
    seat.key("space", ALT)
    seat.key("i", CHORD)
    check_named_history_settings(check, "activate-switches-to-selected-history-panel")


def panel_histories(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("b", CHORD)
    seat.key("space", ("ctrl",))
    check.navigate("Cedar")
    seat.key("a", CHORD)
    check.page("Atlas")
    seat.key("c", CHORD)
    seat.key("space", ("ctrl",))
    check.navigate("Birch")
    seat.key("d", CHORD)
    sidebar_has(check, "named-history-is-shown", "today")
    seat.key("c", CHORD)
    check.page("Birch")
    seat.key("v", CHORD)
    seat.key("i", CHORD)
    check_named_history_settings(check, "previous-shown-target-is-named-history")
    seat.key("Escape")
    seat.key("v", CHORD)
    check.expect_rows("Birch", label="previous-shown-target-is-now-research")
    seat.key("w", ("ctrl",))
    check.page("Cedar")
    check.expect_rows("Cedar", label="close-skips-previous-tab-panel-when-it-is-the-closing-panel")


def check_named_history_settings(check, label):
    sidebar_has(check, f"{label}-visible", "panel settings")
    check.seat.key("a", ("ctrl",))
    check.seat.key("c", ("ctrl",))
    clipboard_becomes(check, label, "Field Notes")


def panel_local_pins(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("p", CHORD)
    check.add("Birch")
    check.expect_rows("Atlas", "Birch", label="pin-and-regular-tab-remain-present")
    seat.key("j", CHORD)
    check.page("Atlas")
    seat.key("s", CHORD)
    check.page("Birch")
    seat.key("j", CHORD)
    seat.key("space", ("ctrl", "shift"))
    check.navigate("Cedar")
    check.expect_rows("Atlas", "Cedar", "Birch", label="pinned-opener-creates-the-next-pin")
    seat.key("j", CHORD)
    check.page("Atlas")
    seat.key("o", CHORD)
    check.expect_rows("Atlas", "Cedar", "Birch", label="close-other-does-not-act-on-a-pin")
    seat.key("period", ALT)
    seat.key("space", ("ctrl",))
    check.navigate("Ember")
    check.add("Delta")
    check.expect_rows("Ember", "Delta", label="other-panel-hides-local-pins")
    seat.key("j", CHORD)
    check.page("Ember")
    seat.key("comma", ALT)
    check.expect_rows("Atlas", "Cedar", "Birch", label="local-pins-return-with-owning-panel")
    seat.key("s", CHORD)
    check.page("Birch")
    seat.key("j", CHORD)
    check.page("Atlas")


def history_bottom(check, _):
    seat = check.seat
    seat.click(*TOP_HISTORY_BUTTON)
    sidebar_has(check, "history-first-page-is-visible", "entry 55")
    seat.key("h", CHORD)
    sidebar_has(check, "history-bottom-shortcut-loads-beyond-the-first-page", "bottom birch")


def button_placement(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("space", ("ctrl",))
    check.navigate("Birch")
    check.expect_rows("Birch", "Atlas", label="shortcut-follows-button-start-policy")
    seat.click(*SIDEBAR_EMPTY)
    check.navigate("Cedar")
    check.expect_rows("Cedar", "Birch", "Atlas", label="left-click-follows-button-start-policy")
    seat.click(*SIDEBAR_EMPTY, button="middle")
    check.navigate("Delta")
    check.expect_rows("Delta", "Cedar", "Birch", "Atlas", label="middle-click-follows-button-start-policy")
    double_click(seat, SIDEBAR_EMPTY)
    check.navigate("Ember")
    check.expect_rows("Ember", "Delta", "Cedar", "Birch", "Atlas", label="double-click-follows-button-start-policy")


def shortcut_menus(check, _):
    seat = check.seat
    check.start("Atlas")
    seat.key("d", ("ctrl",))
    seat.click(*BOOKMARKS_WITH_TOP_HISTORY)
    sidebar_has(check, "bookmark-saved-before-menu", "other bookmarks", "atlas")
    seat.move(*PAGE_MIDDLE)
    seat.key("Down", ALT)
    seat.key("m", CHORD)
    sidebar_has(check, "bookmark-context-menu-open", "copy titles")
    choose_menu_row(seat, 7)
    clipboard_becomes(check, "bookmark-menu-copies-title", "Atlas")
    seat.click(*SIDEBAR_EMPTY, button="right")
    sidebar_has(check, "bookmark-panel-context-menu-open", "collapse all folders",
                bounds=bookmark_popup(SIDEBAR_EMPTY))
    seat.move(*PAGE_MIDDLE)
    choose_menu_row(seat, 1)
    sidebar_has(check, "keyboard-action-collapses-bookmark-folders", "other bookmarks", absent=("atlas",))

    seat.click(*TOP_HISTORY_BUTTON)
    sidebar_has(check, "history-visit-visible", "atlas")
    seat.move(*PAGE_MIDDLE)
    seat.key("Down", ALT)
    seat.key("m", CHORD)
    sidebar_has(check, "history-context-menu-open", "copy urls")
    seat.key("r", ALT)
    seat.key("m", CHORD)
    sidebar_has(check, "reset-closed-menu-but-kept-visit-selection", "copy urls")
    choose_menu_row(seat, 2)
    expected = f"{check.base}/sidebar-atlas.html"
    clipboard_becomes(check, "history-menu-copies-url", expected)


def clipboard_becomes(check, label, expected):
    def observe(image):
        try:
            actual = check.seat.run("wl-paste", "--no-newline")
        except RuntimeError as error:
            if "Nothing is copied" not in str(error):
                raise
            actual = None
        check.observe(image, clipboard=actual)
        return actual if actual == expected else None

    check.wait(label, observe)


def choose_menu_row(seat, position):
    for _ in range(position):
        seat.key("Down", ALT)
    seat.key("space", ALT)


def window_picker_shortcut(probe):
    seat = probe.seat
    control = ("ctrl",)
    probe.navigate("Atlas")
    probe.navigate("Cedar", new=True)
    probe.activate("Atlas")
    source = expect_windows(seat, "Atlas")[expected_title("Atlas")]
    seat.key("n", control)
    expect_windows(seat, "Atlas", "New Tab")
    probe.navigate("Birch")
    destination = expect_windows(seat, "Atlas", "Birch")[expected_title("Birch")]
    focus(seat, source)
    open_destination_picker(probe, "Atlas", "Birch")
    choose_menu_row(seat, 1)
    expect_windows(seat, "Cedar", "Atlas")
    focus(seat, destination)
    probe.rows("Birch", "Atlas")
    require(probe.server.count("Atlas") == 1, "the picker reloaded Atlas instead of moving it")


def check_window_picker(binary, out):
    config = out / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text(WINDOW_PREFS)
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            run_window_seat(binary, out, server, out, window_picker_shortcut)
        finally:
            server.shutdown()
    print("PASS window-picker-shortcut: moved Atlas without reloading", flush=True)


def run_panel_histories(binary, out, base):
    run_case(binary, out / "panel-histories", base, panel_histories, {
        **PANEL_OPTIONS,
        "shortcuts.switch_to_panel_3": "alt-shift-d",
        "shortcuts.switch_to_prev_panel": "alt-shift-v",
        "tabs.activate_after_closing": "next",
    }, THREE_TAB_PANELS)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    parser.add_argument("--case", choices=("panel-histories",))
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error(f"output directory is not empty: {out}")
    server = serve_fixtures()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    binary = args.binary.resolve()
    try:
        if args.case == "panel-histories":
            run_panel_histories(binary, out, base)
            return
        run_case(binary, out / "shortcut-menus", base, shortcut_menus, {
            "sidebar.nav_layout": TOP_HISTORY_NAV_LAYOUT,
            "shortcuts.menu": "alt-shift-m",
            "tabs.askNewBookmarkPlace": False,
        })
        paging_fixture(out / "history-bottom", base)
        run_case(binary, out / "history-bottom", base, history_bottom, {
            "sidebar.nav_layout": TOP_HISTORY_NAV_LAYOUT,
            "shortcuts.scroll_to_active_panel_bottom": "alt-shift-h",
        })
        run_case(binary, out / "button-placement", base, button_placement, {
            "tabs.move_new_tab": "end",
            "tabs.move_new_tab_button": "start",
            "keybindings.kbNewTabInPanelPos": "btn",
            "mouse.tabsPanelLeftClickAction": "tab",
            "mouse.tabsPanelLeftClickTabPos": "btn",
            "mouse.tabsPanelMiddleClickTabPos": "btn",
            "mouse.tabsPanelDoubleClickTabPos": "btn",
        })
        run_case(binary, out / "close-scopes", base, close_scopes, {
            **PANEL_OPTIONS,
            "shortcuts.rm_tabs_above_in_panel": "alt-shift-u",
            "shortcuts.rm_tabs_below_in_panel": "alt-shift-d",
            "shortcuts.rm_tabs_other_in_panel": "alt-shift-o",
        }, PANEL_FIXTURE)
        run_case(binary, out / "panel-navigation", base, panel_navigation, {
            **PANEL_OPTIONS,
            "keybindings.loopPanelsIgnoreHidden": True,
            "shortcuts.loop_panels_forwards": "alt-shift-f",
            "shortcuts.sel_next_panel": "alt-shift-n",
        }, PANEL_FIXTURE + "hidden = true\n")
        run_panel_histories(binary, out, base)
        run_case(binary, out / "panel-local-pins", base, panel_local_pins, {
            "tabs.pinned_position": "panel",
            "tabs.pinned_list": True,
            "shortcuts.pin_tabs": "alt-shift-p",
            "shortcuts.switch_to_tab_0": "alt-shift-j",
            "shortcuts.switch_to_unpinned_tab_0": "alt-shift-s",
            "shortcuts.rm_tabs_other_in_panel": "alt-shift-o",
        })
        check_window_picker(binary, out / "window-picker-shortcut")
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
