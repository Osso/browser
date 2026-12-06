"""Check default menu order, separators, preferences, and settings in the private seat."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import re
from threading import Thread
import time
import tomllib

from bookmarks_check import bookmark_popup
from layout import (BOOKMARK_MENU_ROW_HEIGHT, MENU_ROW_HEIGHT, MENU_WIDTH,
                    HISTORY_ROWS, PANEL_TABS, SCREEN_HEIGHT, SCREEN_WIDTH, SIDEBAR_WIDTH,
                    STYLE, TAB_PITCH, panel_nav_slot)
from panels_check import PREFS, Panels, prepare_profile
from seat import TARGET, Seat
from sidebar_check import require, words
from tab_menu_check import CTRL, DocumentServer, menu_crop, text_positions
from windows_check import browser_windows, close, focus, wait_for

# These are the named auxiliary panel and explicit History control in PANEL_PREFS.
RESEARCH_SHELF = panel_nav_slot(2, 5)
HISTORY_PANEL = panel_nav_slot(4, 5)
HISTORY_DAY_HEADER = (0, HISTORY_ROWS[1], SIDEBAR_WIDTH // 3, TAB_PITCH)
REFERENCE_PANEL = panel_nav_slot(1, 5)
BOOKMARK_ANCHOR = (SIDEBAR_WIDTH // 2, 280)
SIDEBAR = (0, 34, SIDEBAR_WIDTH, 430)
SIDEBAR_NAME = (10, 95, SIDEBAR_WIDTH - 18, 23)
TABS_EDITOR_NAME = (10, 72, SIDEBAR_WIDTH - 18, 24)
SETTINGS_WINDOW = (SIDEBAR_WIDTH, 50, SCREEN_WIDTH - SIDEBAR_WIDTH, SCREEN_HEIGHT - 50)
PANEL_PREFS = PREFS + '''"sidebar.nav_layout" = "panels settings history"
"tabs.pinned_position" = "panel"
"tabs.pinned_list" = true
"mouse.ctrlSelAct" = false
"tabs.move_new_tab" = "end"
[panel_layout]
next_id = 3
[[panel_layout.panels]]
id = 0
name = "Project Tabs"
[[panel_layout.panels]]
id = 1
name = "Reference"
[[panel_layout.auxiliary]]
id = 2
kind = "bookmarks"
name = "Research Shelf"
icon = "bookmarks"
color = "toolbar"
recent = false
'''
OLD_OPEN_IN = ["new_tab", "open_panel", "open_window", "open_private", "new_panel", "open_container"]
CUSTOM = {
    "menu.tab_layout": ["close", "copy_in_window", "reopen"],
    "menu.tab_panel_layout": ["sidebar_settings", "settings", "hide"],
    "menu.bookmark_layout": [{"name": "Open in", "items": OLD_OPEN_IN},
                             {"name": "Sort", "items": ["time_asc", "time_desc"]}, "edit"],
    "menu.bookmark_panel_layout": ["sidebar_settings", "settings", "convert_tabs", "hide"],
}


def seed(profile, server, *, custom=False, icons=True):
    overrides = f'"menu.show_disabled" = {str(not custom).lower()}\n'
    overrides += f'"menu.show_icons" = {str(icons).lower()}\n'
    if custom:
        overrides += "".join(f"{json.dumps(key)} = '{json.dumps(layout)}'\n" for key, layout in CUSTOM.items())
    prefs = prepare_profile(profile, overrides + PANEL_PREFS)
    folder = profile / "data/browser"
    folder.mkdir(parents=True)
    roots = ["Bookmarks Toolbar", "Bookmarks Menu", "Other Bookmarks"]
    nodes = [{"id": i, "kind": "folder", "title": title, "index": i - 1,
              "added": 0, "parent": None, "url": None} for i, title in enumerate(roots, 1)]
    nodes.extend([
        {"id": 4, "kind": "bookmark", "title": "Research Leaf", "parent": 3,
         "url": server.url("Birch"), "added": 1, "index": 0},
        {"id": 5, "kind": "bookmark", "title": "Second Leaf", "parent": 3,
         "url": server.url("Atlas"), "added": 2, "index": 1},
    ])
    (folder / "bookmarks.json").write_text(json.dumps({"next_id": 6, "nodes": nodes}))
    return prefs


def normalize(text):
    return " ".join(re.findall(r"[a-z0-9]+", text.lower()))


def ocr_lines(image, box):
    left, _, _, _ = box
    found = sorted(words(image, box, factor=3, psm=6), key=lambda row: (row[2], row[1]))
    lines = []
    for word, x, y in found:
        if not lines or abs(lines[-1][0][2] - y) > 6:
            lines.append([])
        lines[-1].append((word, x, y))
    return [(normalize(" ".join(word for word, _, _ in sorted(line, key=lambda part: part[1]))),
             min(x for _, x, _ in line) - left, sum(y for _, _, y in line) // len(line)) for line in lines]


def is_label(line, label):
    # OCR sometimes reads a leading menu icon (for example, the container briefcase) as a 1-2 character token.
    icon, _, rest = line.partition(" ")
    return line == label or (len(icon) <= 2 and rest == label)


def find_labels(observed, labels):
    result = []
    for label in labels:
        match = next(((x, y) for line, x, y in observed if is_label(line, normalize(label))), None)
        if match is None:
            return None
        result.append(match)
    return result


def check_order(probe, title, rectangle, labels, pitch, dividers=(), absent=()):
    def observe(image):
        box = rectangle(image)
        if box is None:
            return None
        lines = ocr_lines(image, box)
        probe.observations[title] = {"ocr_rows": lines}
        positions = find_labels(lines, labels)
        if not positions or any(normalize(label) in {line for line, _, _ in lines} for label in absent):
            return None
        gaps = [second[1] - first[1] for first, second in zip(positions, positions[1:])]
        if not all(abs(gap - pitch - (dividers[index] if dividers else 0)) <= 3
                   for index, gap in enumerate(gaps)):
            return None
        return {"labels": labels, "ocr_y_gaps": gaps, "ocr_rows": lines}
    return probe.wait(title, observe)


def tab_layout(probe, *, depth=0):
    return lambda image: menu_crop(image, probe.anchor[0] + depth * MENU_WIDTH)


def check_tab_defaults(probe, prefs):
    probe.navigate("Atlas")
    anchor = probe.row("Atlas")
    divider = STYLE["SEPARATOR"]
    probe.context(anchor)
    probe.submenu("Move to")
    check_order(probe, "default-move-to", tab_layout(probe, depth=1),
                ["New window", "Window", "Reference", "New panel"], MENU_ROW_HEIGHT,
                (0, divider, 0), absent=("Panel",))
    probe.seat.key("Escape")
    probe.context(anchor)
    probe.submenu("Reopen in")
    check_order(probe, "default-reopen-in", tab_layout(probe, depth=1),
                ["New private window", "Reopen in private window", "Work", "New container"],
                MENU_ROW_HEIGHT, (0, divider, 0), absent=("No container", "Open copy in window"))
    probe.seat.key("Escape")
    probe.context(anchor)
    check_order(probe, "default-site-settings", tab_layout(probe),
                ["Copy URL", "Edit title", "Site settings", "Close"], MENU_ROW_HEIGHT, (0, divider, 0),
                absent=("Set color", "Group", "Flatten", "Copy title", "Copy titles"))
    probe.seat.key("Escape")
    probe.context(PANEL_TABS, "Panel settings")
    check_order(probe, "default-tabs-panel-settings", tab_layout(probe),
                ["Panel settings", "Hide panel", "Remove panel"], MENU_ROW_HEIGHT)
    source = window_ids(probe)
    probe.choose("Panel settings")
    wait_settings_window(probe, source)
    probe.text_at("Panel settings", SETTINGS_WINDOW)
    probe.seat.type("Updated Tabs")
    probe.seat.key("Return")
    wait_for("save closed the settings window", lambda: window_ids(probe) == source or None)
    focus(probe.seat, next(iter(source)))
    probe.page("Atlas document")
    probe.wait("saved-tabs-settings", lambda _: next(
        (panel for panel in tomllib.loads(prefs.read_text())["panel_layout"]["panels"]
         if panel["id"] == 0 and panel["name"] == "Updated Tabs"), None))
    probe.context(PANEL_TABS, "Panel settings")
    choose_alt(probe, "Panel settings")
    require(window_ids(probe) == source, "Alt-click must keep the settings inline")
    check_tabs_editor_name(probe, "Updated Tabs")
    probe.seat.key("Escape")
    check_first_selected_site(probe)
    check_move_panel_pin(probe)


def check_first_selected_site(probe):
    probe.seat.key("t", CTRL)
    probe.navigate_url(probe.server.url("Birch").replace("127.0.0.1", "localhost"))
    probe.page("Birch document")
    probe.rows("Atlas", "Birch")
    probe.modified_click("Birch", "ctrl")
    probe.modified_click("Atlas", "ctrl")
    probe.selected("Birch", True)
    probe.selected("Atlas", True)
    probe.context(probe.row("Atlas"), "Site settings")
    probe.choose("Site settings")
    probe.text_at("localhost", SIDEBAR)
    probe.seat.key("Escape")
    probe.seat.key("Escape")


def check_move_panel_pin(probe):
    probe.context(probe.row("Atlas"))
    probe.choose("Pin")
    probe.context(probe.row("Atlas"))
    probe.submenu("Move to")
    probe.choose("Reference", depth=1)
    probe.rows("Birch")
    probe.seat.click(*REFERENCE_PANEL)
    probe.context(probe.row("Atlas"), "Unpin")
    probe.seat.key("Escape")
    probe.seat.click(*PANEL_TABS)


def check_history_icons(probe):
    probe.seat.click(*HISTORY_PANEL)
    probe.text_at("Today", HISTORY_DAY_HEADER, psm=7)
    point = probe.text_at("Atlas", HISTORY_ROWS)
    probe.seat.click(*point, button="right")
    x, _ = probe.text_at("Copy titles", (0, point[1], SIDEBAR_WIDTH, 140))
    probe.seat.key("Escape")
    probe.seat.click(*PANEL_TABS)
    return x


def check_tabs_editor_name(probe, name):
    probe.text_at("Panel settings", SIDEBAR)
    probe.wait(f"inline-{name}", lambda image: find_labels(ocr_lines(image, TABS_EDITOR_NAME), [name]))


def choose_alt(probe, label):
    _, y = probe.menu_item(label)
    probe.seat.move(probe.anchor[0] + MENU_WIDTH // 2, y)
    with ThreadPoolExecutor(max_workers=1) as pool:
        key = pool.submit(probe.seat.run, "wtype", "-M", "alt", "-s", "950", "-m", "alt")
        time.sleep(.4)
        probe.seat._pointer("click left")
        key.result()
    probe.no_menu(label)


def window_ids(probe):
    return {window["id"] for window in browser_windows(probe.seat)}


def wait_settings_window(probe, source):
    def opened():
        windows = browser_windows(probe.seat)
        return next((window for window in windows
                     if window["id"] not in source and window["title"] == "Panel settings"), None)
    return wait_for("separate settings window did not open", opened)


def check_inline_tab_settings(probe):
    source = window_ids(probe)
    probe.context(PANEL_TABS, "Settings in sidebar")
    probe.choose("Settings in sidebar")
    check_tabs_editor_name(probe, "Project Tabs")
    require(window_ids(probe) == source, "Settings in sidebar must not create a window")
    probe.seat.key("Escape")
    probe.context(PANEL_TABS, "Settings in sidebar")
    choose_alt(probe, "Settings in sidebar")
    wait_settings_window(probe, source)
    probe.text_at("Panel settings", SETTINGS_WINDOW)
    probe.press_text("Cancel", SETTINGS_WINDOW)
    wait_for("cancel closed the settings window", lambda: window_ids(probe) == source or None)
    probe.page("Birch document")


def bookmark_rect(anchor, *, skip_icon=False):
    x, y, right, bottom = bookmark_popup(anchor)
    if skip_icon:
        x += STYLE["ICON"] + 8
    return x, y, right - x, bottom - y


def bookmark_point(probe, anchor, label, *, skip_icon=False):
    box = bookmark_rect(anchor, skip_icon=skip_icon)
    labels = [label, "Openin"] if label == "Open in" else [label]
    def locate(image):
        return next((point for item in labels for point in text_positions(image, item, box)), None)
    return probe.wait(f"bookmark-choice-{label}", locate)


def click_bookmark_item(probe, anchor, label, *, alt=False, skip_icon=False):
    position = bookmark_point(probe, anchor, label, skip_icon=skip_icon)
    if alt:
        probe.modified_click_at(position, "alt")
    else:
        probe.seat.click(*position)


def check_bookmark_open_in(probe, *, custom):
    probe.seat.click(*RESEARCH_SHELF)
    anchor = probe.text_at("Research Leaf", SIDEBAR)
    probe.seat.click(*anchor, button="right")
    click_bookmark_item(probe, anchor, "Open in")
    windows = ["New window", "Open in private window"]
    first = "Project Tabs" if custom else "Updated Tabs"
    panels = [f"Open in {first}", "Open in Reference"]
    labels = [*windows, *panels, "New panel", "Open in Work"]
    pitch = BOOKMARK_MENU_ROW_HEIGHT
    if custom:
        old_labels = ["New tab", *panels, *windows, "New panel", "Open in Work"]
        check_order(probe, "stored-bookmark-open-in", lambda _: bookmark_rect(anchor), old_labels, pitch)
    else:
        divider = 9  # bookmark menu uses a 1px rule with a 4px margin above and below
        check_order(probe, "default-bookmark-open-in", lambda _: bookmark_rect(anchor, skip_icon=True), labels, pitch,
                    (0, divider, 0, 0, divider), absent=("New tab", "Panel", "Container"))
    x, _ = probe.text_at("New window", bookmark_rect(anchor))
    probe.observations["bookmark-open-label-x"] = x
    probe.seat.key("Escape")
    if custom:
        probe.seat.click(*anchor, button="right")
        bookmark_point(probe, anchor, "Open in")
        probe.wait("inactive-sort-hidden", lambda image: not text_positions(image, "Sort", bookmark_rect(anchor)) or None)
        probe.seat.key("Escape")
    else:
        check_bookmark_sort(probe, anchor)
    return x


def check_bookmark_sort(probe, anchor):
    second = probe.text_at("Second Leaf", SIDEBAR)
    probe.modified_click_at(anchor, "ctrl")
    probe.modified_click_at(second, "ctrl")
    probe.seat.click(*anchor, button="right")
    click_bookmark_item(probe, anchor, "Sort")
    click_bookmark_item(probe, anchor, "Newest first", skip_icon=True)

    path = probe.seat.out / "data/browser/bookmarks.json"

    def sorted_leaves():
        nodes = json.loads(path.read_text())["nodes"]
        indices = {node["title"]: node["index"] for node in nodes if node["parent"] == 3}
        return indices if indices == {"Second Leaf": 0, "Research Leaf": 1} else None

    probe.observations["bookmarks-newest-first"] = wait_for("bookmark sort did not persist", sorted_leaves)
    probe.seat.key("Escape")


def click_inactive_conversion(probe):
    rect = bookmark_rect(BOOKMARK_ANCHOR, skip_icon=True)
    _, y = probe.text_at("Switch to recent view", rect)
    row = (rect[0], y + BOOKMARK_MENU_ROW_HEIGHT - 12, rect[2], 25)
    probe.seat.click(*probe.text_at("Convert to tabs panel", row, psm=7))
    probe.text_at("Choose root", rect)


def check_bookmark_panel(probe, prefs, *, custom):
    probe.seat.click(*BOOKMARK_ANCHOR, button="right")
    rect = bookmark_rect(BOOKMARK_ANCHOR)
    x, _ = probe.text_at("Panel settings", rect)
    probe.observations["panel-settings-label-x"] = x
    source = window_ids(probe)
    if custom:
        check_custom_bookmark_settings(probe, prefs, source, rect)
    else:
        check_default_bookmark_settings(probe, prefs, source)
    return x


def check_custom_bookmark_settings(probe, prefs, source, rect):
    probe.wait("inactive-convert-hidden", lambda image: not text_positions(image, "Convert to tabs panel", rect) or None)
    click_bookmark_item(probe, BOOKMARK_ANCHOR, "Settings in sidebar")
    check_inline_bookmark_settings(probe, source, "Research Shelf")
    probe.seat.click(*BOOKMARK_ANCHOR, button="right")
    click_bookmark_item(probe, BOOKMARK_ANCHOR, "Settings in sidebar", alt=True)
    check_bookmark_settings_window(probe, source, "bookmark-sidebar-alt-window")
    probe.press_text("Cancel", SETTINGS_WINDOW)
    wait_for("cancel closed the bookmark settings window", lambda: window_ids(probe) == source or None)
    probe.page("Birch document")
    store = tomllib.loads(prefs.read_text())
    for key, value in CUSTOM.items():
        require(json.loads(store[key]) == value, f"{key} changed: {store[key]}")


def check_default_bookmark_settings(probe, prefs, source):
    click_inactive_conversion(probe)
    click_bookmark_item(probe, BOOKMARK_ANCHOR, "Panel settings")
    check_bookmark_settings_window(probe, source, "bookmark-settings-window")
    probe.seat.type("Updated Shelf")
    probe.press_text("Save", SETTINGS_WINDOW)
    wait_for("save closed the bookmark settings window", lambda: window_ids(probe) == source or None)
    probe.page("Birch document")
    probe.wait("saved-bookmarks-settings", lambda _: next(
        (panel for panel in tomllib.loads(prefs.read_text())["panel_layout"]["auxiliary"]
         if panel["id"] == 2 and panel["name"] == "Updated Shelf"), None))
    probe.seat.click(*BOOKMARK_ANCHOR, button="right")
    click_bookmark_item(probe, BOOKMARK_ANCHOR, "Panel settings", alt=True)
    check_inline_bookmark_settings(probe, source, "Updated Shelf")


def check_inline_bookmark_settings(probe, source, name):
    probe.text_at("Panel name", SIDEBAR)
    probe.text_at(name, SIDEBAR_NAME, psm=7)
    require(window_ids(probe) == source, "inline bookmark settings must not create a window")
    probe.observations[f"inline-bookmark-{name}"] = sorted(source)
    probe.seat.key("Escape")


def check_bookmark_settings_window(probe, source, observation):
    popup = wait_settings_window(probe, source)
    probe.text_at("Panel name", SETTINGS_WINDOW)
    probe.text_at("Research Shelf", SETTINGS_WINDOW)
    probe.observations[observation] = {"source_ids": sorted(source), "popup_id": popup["id"]}


def run_case(binary, server, profile, *, custom=False, icons=True, tabs_only=False):
    prefs = seed(profile, server, custom=custom, icons=icons)
    with Seat([str(binary)], profile, scale=1.0) as seat:
        seat.wait_for_window("browser")
        probe = Panels(seat, server)
        try:
            if not custom:
                check_tab_defaults(probe, prefs)
            else:
                probe.navigate("Atlas")
                probe.navigate("Birch", new=True)
                source = browser_windows(seat)[0]["id"]
                seat.key("n", CTRL)
                wait_for("copy destination window did not open", lambda: len(browser_windows(seat)) == 2 or None)
                focus(seat, source)
                probe.context(probe.row("Atlas"), "Open copy in window")
                check_order(probe, "stored-tab-layout", tab_layout(probe),
                            ["Close", "Open copy in window", "Reopen in"], MENU_ROW_HEIGHT)
                probe.seat.key("Escape")
                destination = next(window for window in window_ids(probe) if window != source)
                close(seat, destination)
                wait_for("copy destination window did not close", lambda: window_ids(probe) == {source} or None)
                focus(seat, source)
                check_inline_tab_settings(probe)
            history_x = check_history_icons(probe)
            if tabs_only:
                return {"history": history_x}
            bookmark_x = check_bookmark_open_in(probe, custom=custom)
            panel_x = check_bookmark_panel(probe, prefs, custom=custom)
            return {"history": history_x, "bookmark": bookmark_x, "bookmark panel": panel_x}
        finally:
            (profile / "observations.json").write_text(json.dumps(probe.observations, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--tabs-only", action="store_true", help="Skip the bookmark menu checks")
    args = parser.parse_args()
    binary = TARGET.resolve() / "debug/browser"
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            shown = run_case(binary, server, args.out.resolve() / "default", tabs_only=args.tabs_only)
            hidden = run_case(binary, server, args.out.resolve() / "custom", custom=True, icons=False,
                              tabs_only=args.tabs_only)
            for menu, with_icon in shown.items():
                without_icon = hidden[menu]
                require(with_icon - without_icon >= STYLE["ICON"],
                        f"{menu} menu icon did not clear: {with_icon=} {without_icon=}")
        finally:
            server.shutdown()
    print(f"PASS: default orders, separator gaps, persisted custom layouts, preferences, and settings. {args.out}")


if __name__ == "__main__":
    main()
