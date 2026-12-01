"""W2e acceptance checks for mouse gestures and rebindable sidebar commands.

Run from scripts/: python mouse_check.py OUT [--binary PATH]
Build the browser and vpointer example first. Input goes only to the nested
niri instance in the private headless seat.
"""

import argparse
import json
import time
from pathlib import Path

from config_check import Checks, filter_rows, prefs, region_text
from layout import (
    CONFIG_ROW_ACTION, CONFIG_VALUE_EDIT, PAGE_MIDDLE, SETTINGS_BUTTON, SIDEBAR_EMPTY,
    SIDEBAR_WIDTH, TAB_LIST_REGION, TAB_LIST_TOP, seat_px,
)
from seat import Seat, TARGET, serve_fixtures
from sidebar_check import Check, TABS, panel_button, require


SHORTCUT = "shortcuts.activate_prev_active_tab"
NEW_CHORD = "alt-shift-k"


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
    offset = seat_px(52)
    action = CONFIG_ROW_ACTION[0], CONFIG_ROW_ACTION[1] + offset
    value = CONFIG_VALUE_EDIT[0], CONFIG_VALUE_EDIT[1] + offset
    page = (SIDEBAR_WIDTH, TAB_LIST_TOP, 1280, 350)
    checks.check(seat, "shortcut-section-visible", lambda image: contains_text(image, page, "unbound"))
    seat.click(*action)
    seat.click(*value)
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
    seat.click(*SETTINGS_BUTTON)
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
        check.wait("sweep-does-not-close-before-release", lambda image: matching_rows(check, image, first, second, third))
    finally:
        seat._pointer("up middle")
    check.wait("sweep-closes-only-range", lambda image: matching_rows(check, image, first))


def duplicate_visible(image, title):
    text = region_text(image, TAB_LIST_REGION)
    if text.count(title.lower()) == 2 and "close" not in text and "reload" not in text:
        return text
    return None


def restarted(check):
    require(prefs(check.seat).get(SHORTCUT) == NEW_CHORD, repr(prefs(check.seat)))
    check.start("Atlas")
    check.add("Birch")
    check.seat.key("k", ("alt", "shift"))
    check.page("Atlas")


def run_case(binary, out, base, action, values=None):
    checks = Checks()
    path = out / "config/browser/prefs.toml"
    if values:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("".join(f'"{name}" = {json.dumps(value)}\n' for name, value in values.items()))
    with Seat([str(binary)], out, scale=1, env={"RUST_LOG": "browser=debug"}) as seat:
        seat.wait_for_window("browser")
        check = Check(seat, base)
        try:
            action(check, checks)
        finally:
            (out / "observations.json").write_text(json.dumps(check.observations + checks.results, indent=2))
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
