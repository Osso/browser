"""W2e acceptance checks for mouse gestures and rebindable sidebar commands.

Run from scripts/: python mouse_check.py OUT [--binary PATH]
Build the browser and vpointer example first. Input goes only to the nested
niri instance in the private headless seat.
"""

import argparse
import json
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from config_check import Checks, filter_rows, prefs, region_text
from history_check import click_word
from layout import (
    BACK,
    CONFIG_SHORTCUT_ACTION,
    CONFIG_SHORTCUT_EDIT,
    CONFIG_SHORTCUT_REGION,
    FORWARD,
    GRID_INSET,
    MARGIN,
    PAGE_MIDDLE,
    PINNED_SIZE,
    RELOAD,
    SCREEN_HEIGHT,
    SIDEBAR_EMPTY,
    SIDEBAR_TOP,
    SIDEBAR_WIDTH,
    STYLE,
    TAB_LIST_REGION,
    page_crop,
    sidebar_button,
    tab_row,
)
from PIL import Image
from seat import TARGET, Seat, serve_fixtures
from sidebar_check import TABS, Check, digit, panel_button, require

SHORTCUT = "shortcuts.activate_prev_active_tab"
NEW_CHORD = "alt-shift-k"
SWEEP_ACCENT = (71, 207, 255)
TREE_CHORDS = {
    "shortcuts.new_tab_as_first_child": "alt-shift-j",
    "shortcuts.new_tab_as_last_child": "alt-shift-l",
    "shortcuts.switch_to_parent_tab": "alt-shift-a",
    "shortcuts.fold_branch": "alt-shift-f",
    "shortcuts.switch_to_unpinned_tab_1": "alt-shift-b",
    "shortcuts.expand_branch": "alt-shift-g",
    "shortcuts.move_tabs_up": "alt-shift-m",
    "shortcuts.search": "alt-shift-s",
}


def double_click(seat, point):
    seat.move(*point)
    seat._pointer("click left")
    seat._pointer("click left")


def press(seat, button, point):
    seat.move(*point)
    seat._pointer(f"down {button}")


def contains_text(image, box, text):
    observed = region_text(image, box)
    return text in observed, observed


def edit_shortcut(seat, checks):
    filter_rows(seat, SHORTCUT)
    checks.check(seat, "shortcut-section-visible", lambda image: contains_text(image, CONFIG_SHORTCUT_REGION, "unbound"))
    require(checks.results[-1]["ok"], "the shortcuts section was not visible")
    seat.click(*CONFIG_SHORTCUT_ACTION)
    seat.click(*CONFIG_SHORTCUT_EDIT)
    seat.key("a", ("ctrl",))
    seat.type("Alt+Shift+K")
    seat.key("Return")
    checks.check(seat, "shortcut-saved-in-profile", lambda _: (prefs(seat).get(SHORTCUT) == NEW_CHORD, repr(prefs(seat))))
    require(checks.results[-1]["ok"], "the new shortcut was not persisted")


def defaults(check, checks):
    seat = check.seat
    check.start("Atlas")
    seat.key("period", ("alt",))
    seat.key("space", ("ctrl",))
    check.navigate("Birch")
    check.expect_rows("Birch", label="alt-period-and-control-space")
    seat.move(*panel_button(seat.screenshot("tabs-button"), TABS))
    seat.scroll(-1)
    check.page("Birch")
    seat.key("comma", ("alt",))
    check.page("Atlas")
    check.expect_rows("Atlas", label="alt-comma-returns-to-tabs")
    seat.click(*SIDEBAR_EMPTY, button="middle")
    check.navigate("Cedar")
    check.wait("blank-middle-opens-tab", lambda image: matching_rows(check, image, "Cedar", "Atlas"))
    double_click(seat, SIDEBAR_EMPTY)
    check.navigate("Delta")
    check.wait("blank-double-opens-tab", lambda image: matching_rows(check, image, "Delta", "Cedar", "Atlas"))
    # The Reddit tab opened by Alt+Period remains visible in the header.
    seat.click(*sidebar_button(4))
    edit_shortcut(seat, checks)
    seat.key("k", ("alt", "shift"))
    check.page("Delta")
    check.observe(seat.screenshot("shortcut-works-without-restart"), shortcut=prefs(seat))


def matching_rows(check, image, *titles):
    rows = check.rows(image)
    return rows if set(rows) == set(titles) else None


def wheel_and_hold(check):
    seat = check.seat
    check.start("Atlas")
    check.add("Birch")
    check.add("Cedar")
    _, rows = check.wait("three-tabs", lambda image: matching_rows(check, image, "Atlas", "Birch", "Cedar"))
    order = sorted(rows, key=lambda title: rows[title][1])
    first, second, third = order
    check.select(first, rows)
    seat.move(*SIDEBAR_EMPTY)
    seat.scroll(1)
    check.page(first)
    seat.move(*PAGE_MIDDLE)
    check.page(second)
    # Hold right on the first row; duplicate as a child without opening a menu.
    x = SIDEBAR_WIDTH * 2 // 3
    y = rows[first][1]
    press(seat, "right", (x, y))
    try:
        time.sleep(0.45)
    finally:
        seat._pointer("up right")
    check.page(first)
    check.wait("hold-opens-child-without-menu", lambda image: duplicate_visible(image, first))
    # With the duplicate added, use the visible starting and ending rows.
    _, rows = check.wait("visible-sweep-origin", lambda image: matching_rows(check, image, first, second, third))
    press(seat, "middle", (x, rows[second][1]))
    try:
        seat.move(x, rows[third][1])
        check.wait("sweep-does-not-close-before-release", lambda image: sweep_outlines(check, image, rows, first, second, third))
    finally:
        seat._pointer("up middle")
    check.wait("sweep-closes-only-range", lambda image: matching_rows(check, image, first))


def sweep_outlines(check, image, rows, untouched, start, end):
    with Image.open(image) as screenshot:
        screenshot = screenshot.convert("RGB")
        colors = {title: screenshot.getpixel((MARGIN, rows[title][1]))
                  for title in (untouched, start, end)}
    check.observe(image, sweep_colors=colors)
    if colors[start] == colors[end] == SWEEP_ACCENT and colors[untouched] != SWEEP_ACCENT:
        return colors
    return None


def duplicate_visible(image, title):
    text = region_text(image, TAB_LIST_REGION)
    if text.count(title.lower()) == 2 and "close" not in text and "reload" not in text:
        return text
    return None


def tree_shortcuts(check):
    seat = check.seat
    check.start()
    press_key = lambda key: seat.key(key, ("alt", "shift"))
    press_key("j")
    check.navigate("Birch")
    press_key("a")
    check.page("Atlas")
    press_key("l")
    check.navigate("Cedar")
    seat.key("space", ("ctrl", "shift"))
    check.navigate("Delta")
    image, rows = check.expect_rows("Atlas", "Birch", "Cedar", "Delta", label="child-and-sibling-placement")
    for child in ("Birch", "Cedar", "Delta"):
        check.indent(image, rows, child, "Atlas", STYLE["INDENT"])
    check.select("Atlas", rows)
    press_key("f")
    check.expect_rows("Atlas", label="fold-shortcut-hides-children")
    press_key("b")
    check.page("Birch")
    _, rows = check.expect_rows("Atlas", "Birch", "Cedar", "Delta", label="numbered-shortcut-reveals-folded-child")
    check.select("Atlas", rows)
    press_key("f")
    press_key("g")
    _, rows = check.expect_rows("Atlas", "Birch", "Cedar", "Delta", label="expand-shortcut-reveals-children")
    check.select("Cedar", rows)
    press_key("m")
    check.expect_rows("Atlas", "Cedar", "Birch", "Delta", label="move-up-carries-tab")
    seat.key("Down", ("alt",))
    check.page("Cedar")
    seat.key("Down", ("alt",))
    seat.key("space", ("alt",))
    check.page("Birch")
    seat.key("e", ("ctrl",))
    check.wait("sidebar-toggle-hides-rows", lambda image: matching_rows(check, image))
    seat.key("e", ("ctrl",))
    check.expect_rows("Atlas", "Cedar", "Birch", "Delta", label="sidebar-toggle-restores-rows")
    press_key("s")
    seat.type("edar")
    check.expect_rows("Atlas", "Cedar", label="rebound-search-filters-tab-rows")


def retarget_folded_branch(check):
    seat = check.seat
    check.start("Atlas")
    seat.key("j", ("alt", "shift"))
    check.navigate("Birch")
    _, rows = check.expect_rows("Atlas", "Birch", label="child-exists-before-retarget")
    check.select("Atlas", rows)
    seat.key("f", ("alt", "shift"))
    _, rows = check.expect_rows("Atlas", label="child-is-hidden-before-retarget")
    seat.key("Down", ("alt",))  # Select the folded row without activating another tab.
    seat.click(SIDEBAR_WIDTH - STYLE["NEW_TAB_BUTTON"] // 2,
               rows["Atlas"][1] + STYLE["TAB_HEIGHT"] + MARGIN, button="middle")
    check.page("Cedar")
    seat.key("g", ("alt", "shift"))
    check.wait("hidden-child-also-changed-to-cedar", lambda image: duplicate_visible(image, "Cedar"))


def modifier_selection_and_sweep(check):
    seat = check.seat
    check.start("Atlas")
    check.add("Birch")
    check.add("Cedar")
    _, rows = check.wait("selection-fixture", lambda image: matching_rows(check, image, "Atlas", "Birch", "Cedar"))
    count_box = (SIDEBAR_WIDTH - STYLE["TAB_HEIGHT"] - MARGIN,
                 SCREEN_HEIGHT - STYLE["TAB_HEIGHT"], SIDEBAR_WIDTH, SCREEN_HEIGHT)

    def selected_count(expected):
        def find(image):
            text = digit(image, count_box)
            check.observe(image, selection_count=text)
            return True if text == expected else None
        return find

    x = SIDEBAR_WIDTH * 2 // 3
    seat.click(x, rows["Atlas"][1])
    check.page("Atlas")
    seat.key("Down", ("alt",))
    check.wait("a-single-selected-row-has-a-count", selected_count("1"))
    seat.key("r", ("alt",))
    check.wait("cleared-selection-has-no-count", selected_count(""))
    with ThreadPoolExecutor(max_workers=1) as pool:
        held = pool.submit(seat.run, "wtype", "-M", "ctrl", "-s", "700", "-m", "ctrl")
        time.sleep(0.25)
        seat.click(x, rows["Birch"][1])
        held.result()
    check.wait("ctrl-click-includes-active-row", selected_count("2"))
    check.page("Atlas")
    seat.key("r", ("alt",))
    order = sorted(rows, key=lambda title: rows[title][1])
    press(seat, "right", (x, rows[order[0]][1]))
    try:
        seat.move(x, rows[order[1]][1])
        check.wait("right-sweep-shows-selected-count", selected_count("2"))
    finally:
        seat._pointer("up right")
    menu_box = (x, 0, x + SIDEBAR_WIDTH, SCREEN_HEIGHT)

    def find_menu(image):
        text = region_text(image, menu_box)
        return text if "copy titles" in text else None

    image, _ = check.wait("right-sweep-opens-multi-tab-menu", find_menu)
    click_word(seat, image, menu_box, "titles")
    copied = seat.run("wl-paste", "--no-newline")
    require(copied == "\n".join(order[:2]), f"sweep copied the wrong rows: {copied!r}")
    check.observe(image, copied=copied)
    check.page("Atlas")


PANEL_FIXTURE = '''
[panel_layout]
next_id = 82

[[panel_layout.panels]]
id = 0
name = "Tabs"

[[panel_layout.panels]]
id = 42
name = "Research"

[[panel_layout.auxiliary]]
id = 81
kind = "history"
name = "Field Notes"
icon = "search"
color = "toolbar"
'''


def panel_shortcut_targets(check):
    seat = check.seat
    check.start("Atlas")
    editor_box = (0, SIDEBAR_TOP + STYLE["NAV_HEIGHT"], SIDEBAR_WIDTH, SCREEN_HEIGHT // 2)

    def editor(name):
        def find(image):
            text = region_text(image, editor_box)
            check.observe(image, editor=text)
            return text if "panel settings" in text and name in text else None
        return find

    seat.key("u", ("alt", "shift"))
    seat.key("i", ("alt", "shift"))
    check.wait("shortcut-opens-generated-tab-panel-settings", editor("research"))
    seat.key("Escape")
    seat.key("y", ("alt", "shift"))
    seat.key("i", ("alt", "shift"))
    check.wait("shortcut-opens-keyed-history-panel-settings", editor("field notes"))
    seat.key("Escape")
    seat.key("u", ("alt", "shift"))
    seat.key("v", ("alt", "shift"))
    seat.key("i", ("alt", "shift"))
    check.wait("previous-panel-returns-to-named-history", editor("field notes"))


def duplicate_history(check):
    seat = check.seat
    check.start("Atlas")
    check.navigate("Birch")
    check.navigate("Cedar")
    seat.click(*BACK)
    check.page("Birch")
    seat.key("d", ("alt", "shift"))
    check.wait("duplicate-active", lambda image: duplicate_visible(image, "Birch"))
    seat.click(*FORWARD)
    check.page("Cedar")
    seat.click(*BACK)
    check.page("Birch")
    seat.click(*BACK)
    check.page("Atlas")
    check.expect_rows("Birch", "Atlas", label="original-history-remains-on-separate-tab")


def pinned_duplicate_and_numbered_target(check):
    seat = check.seat
    check.start("Atlas")
    check.navigate("Birch")
    seat.key("p", ("alt", "shift"))
    check.expect_rows(label="source-is-pinned-not-an-unpinned-row")
    pin = (GRID_INSET + PINNED_SIZE // 2, SIDEBAR_TOP + STYLE["NAV_HEIGHT"] + PINNED_SIZE // 2)
    seat.click(*pin, button="middle")
    check.expect_rows("Birch", label="pinned-source-duplicates-into-the-tab-panel")
    seat.click(*BACK)
    check.page("Atlas")
    seat.click(*pin)
    check.page("Birch")
    seat.key("j", ("alt", "shift"))
    check.page("Atlas")


def clear_site_cookie(check, gesture=None):
    seat = check.seat
    current = f"{check.base}/input-cookie.html"
    other = current.replace("127.0.0.1", "localhost")
    box = page_crop(0, 15, 450, 100)

    def navigate(url):
        seat.key("l", ("ctrl",))
        seat.type(url)
        seat.key("Return")

    def see(message):
        return lambda image: message if message in region_text(image, box) else None

    navigate(other + "?set")
    check.wait("unrelated-host-has-cookie", see("cookie present"))
    navigate(current + "?set")
    check.wait("current-host-has-cookie", see("cookie present"))
    navigate(current)
    check.wait("current-host-keeps-cookie", see("cookie present"))
    if gesture:
        press(seat, gesture, tab_row(0))
        time.sleep(0.35)
        seat._pointer(f"up {gesture}")
    else:
        double_click(seat, tab_row(0))
    check.wait("cookie-clear-completes", lambda _: True if "Cleared cookies for 127.0.0.1" in (seat.out / "app.log").read_text() else None)
    seat.click(*RELOAD)
    check.wait("current-host-cookie-is-gone", see("cookie absent"))
    navigate(other)
    check.wait("unrelated-host-cookie-is-unchanged", see("cookie present"))


def horizontal_panels(check):
    seat = check.seat
    check.start()
    for title in ("Birch", "Cedar"):
        seat.key("period", ("alt",))
        seat.key("space", ("ctrl",))
        check.navigate(title)
    seat.key("comma", ("alt",))
    seat.key("comma", ("alt",))
    check.page("Atlas")
    seat.move(*SIDEBAR_EMPTY)
    seat._pointer("scrollx 1")
    seat._pointer("scrollx 1")
    check.page("Birch")
    time.sleep(0.32)
    seat._pointer("scrollx 1")
    check.page("Cedar")


def restarted(check):
    require(prefs(check.seat).get(SHORTCUT) == NEW_CHORD, repr(prefs(check.seat)))
    check.start("Atlas")
    check.add("Birch")
    check.seat.key("k", ("alt", "shift"))
    check.page("Atlas")


def run_case(binary, out, base, action, values=None, panel_layout=""):
    checks = Checks()
    path = out / "config/browser/prefs.toml"
    if values:
        path.parent.mkdir(parents=True, exist_ok=True)
        overrides = "".join(f'"{name}" = {json.dumps(value)}\n' for name, value in values.items())
        path.write_text(overrides + panel_layout)
    with Seat([str(binary)], out, scale=1, env={"RUST_LOG": "browser=debug"}) as seat:
        seat.wait_for_window("browser")
        check = Check(seat, base)
        try:
            action(check, checks)
        finally:
            (out / "observations.json").write_text(json.dumps(check.observations + checks.results, indent=2))
    failed = [result["step"] for result in checks.results if not result["ok"]]
    if failed:
        raise AssertionError(f"{out.name}: failed checks: {', '.join(failed)}; see {out / 'observations.json'}")
    print(f"PASS {out.name}: {check.n} sidebar screenshots", flush=True)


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
    try:
        run_case(args.binary.resolve(), out / "defaults", base, defaults)
        second = out / "restart/config/browser"
        second.mkdir(parents=True, exist_ok=True)
        persisted = (out / "defaults/config/browser/prefs.toml").read_text()
        (second / "prefs.toml").write_text(persisted)
        run_case(args.binary.resolve(), out / "restart", base, lambda check, _: restarted(check))
        run_case(args.binary.resolve(), out / "tree-shortcuts", base, lambda check, _: tree_shortcuts(check), TREE_CHORDS)
        run_case(args.binary.resolve(), out / "selection-sweep", base,
                 lambda check, _: modifier_selection_and_sweep(check), {
                     "menu.tab_layout": '["copy_titles"]',
                 })
        run_case(args.binary.resolve(), out / "retarget-folded-branch", base,
                 lambda check, _: retarget_folded_branch(check), {
                     **TREE_CHORDS,
                     "mouse.newTabMiddleClickAction": "reopen",
                 }, f'''
[panel_layout]
next_id = 1

[[panel_layout.panels]]
id = 0
name = "Tabs"
new_tab_buttons = [{{ url = "{base}/sidebar-cedar.html" }}]
''')
        run_case(args.binary.resolve(), out / "panel-shortcut-targets", base, lambda check, _: panel_shortcut_targets(check), {
            "shortcuts.switch_to_panel_1": "alt-shift-u",
            "shortcuts.switch_to_panel_2": "alt-shift-y",
            "shortcuts.switch_to_prev_panel": "alt-shift-v",
            "shortcuts.open_panel_config": "alt-shift-i",
        }, PANEL_FIXTURE)
        run_case(args.binary.resolve(), out / "duplicate-history", base, lambda check, _: duplicate_history(check), {
            "shortcuts.duplicate_tabs": "alt-shift-d",
        })
        run_case(args.binary.resolve(), out / "pinned-duplicate", base, lambda check, _: pinned_duplicate_and_numbered_target(check), {
            "mouse.tabPinnedMiddleClick": "duplicate",
            "shortcuts.pin_tabs": "alt-shift-p",
            "shortcuts.switch_to_tab_0": "alt-shift-j",
        })
        run_case(args.binary.resolve(), out / "clear-site-cookie", base, lambda check, _: clear_site_cookie(check), {
            "mouse.tabDoubleClick": "clear_cookies",
        })
        for button in ("left", "right"):
            run_case(args.binary.resolve(), out / f"clear-site-cookie-long-{button}", base,
                     lambda check, _, gesture=button: clear_site_cookie(check, gesture), {
                         f"mouse.tabLong{button.title()}Click": "clear_cookies",
                         "mouse.longClickDelay": 200,
                     })
        run_case(args.binary.resolve(), out / "horizontal-panels", base, lambda check, _: horizontal_panels(check), {
            "sidebar.hide_empty_panels": False,
            "mouse.hScrollAction": "switch_panels",
            "mouse.onePanelSwitchPerScroll": True,
            "mouse.navSwitchPanelsDelay": 300,
        })
        run_case(args.binary.resolve(), out / "wheel-hold-sweep", base, lambda check, _: wheel_and_hold(check), {
            "mouse.scrollThroughTabs": "psp",
            "mouse.tabLongRightClick": "dup_child",
            "mouse.longClickDelay": 200,
            "mouse.multipleMiddleClose": True,
        })
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    main()
