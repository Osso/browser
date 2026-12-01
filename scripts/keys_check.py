"""Check sidebar shortcut scopes in the private headless seat.

Run from scripts/: python keys_check.py OUT after building bins and examples.
"""

import argparse
from pathlib import Path

from config_check import region_text
from layout import SCREEN_HEIGHT, SIDEBAR_TOP, SIDEBAR_WIDTH, STYLE
from mouse_check import PANEL_FIXTURE, run_case
from seat import TARGET, serve_fixtures

ALT = ("alt",)
CHORD = ("alt", "shift")
SIDEBAR = (0, SIDEBAR_TOP, SIDEBAR_WIDTH, SCREEN_HEIGHT - SIDEBAR_TOP)
PANEL_OPTIONS = {
    "sidebar.nav_inline": False,
    "sidebar.subpanel_bookmarks": False,
    "sidebar.subpanel_history": False,
    "shortcuts.switch_to_panel_0": "alt-shift-a",
    "shortcuts.switch_to_panel_1": "alt-shift-b",
    "shortcuts.switch_to_panel_2": "alt-shift-c",
    "shortcuts.open_panel_config": "alt-shift-i",
}


def sidebar_has(check, label, *terms):
    def observe(image):
        text = region_text(image, SIDEBAR)
        check.observe(image, sidebar=text)
        return text if all(term in text for term in terms) else None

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
    sidebar_has(check, "activate-switches-to-selected-history-panel", "panel settings", "field notes")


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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error(f"output directory is not empty: {out}")
    server = serve_fixtures()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    binary = args.binary.resolve()
    try:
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
        run_case(binary, out / "panel-local-pins", base, panel_local_pins, {
            "tabs.pinned_position": "panel",
            "tabs.pinned_list": True,
            "shortcuts.pin_tabs": "alt-shift-p",
            "shortcuts.switch_to_tab_0": "alt-shift-j",
            "shortcuts.switch_to_unpinned_tab_0": "alt-shift-s",
            "shortcuts.rm_tabs_other_in_panel": "alt-shift-o",
        })
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
