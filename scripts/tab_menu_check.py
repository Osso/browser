"""Tab and panel context menus in a private cage + nested niri seat.

Run from scripts/: python tab_menu_check.py OUT [--case CASE]
Build first: cargo build --bin browser --example vpointer. Set CARGO_TARGET_DIR only for a custom build directory.
"""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from functools import partial
from http.cookies import SimpleCookie
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import re
from threading import Event, Lock, Thread
import time
import tomllib

import seat
from layout import (CONFIG_FILTER, CONFIG_ROW_ACTION, DOCUMENT_CROP, DOCUMENT_SESSION_CROP,
                    FIRST_PINNED_TILE, GROUP_CROP, NOTICE_REGION, SETTINGS_BUTTON, STYLE,
                    MENU_ROW_HEIGHT, MENU_WIDTH, PAGE_MIDDLE, PAGE_X, PAGE_Y, PANEL_TABS, SCREEN_HEIGHT,
                    SCREEN_WIDTH, SECOND_PINNED_TILE, SIDEBAR_WIDTH, TAB_LIST_TOP, TAB_PITCH,
                    TAB_TITLE_STRIP, TEXT_SCALE, bookmark_popup, is_menu_face, is_menu_top, menu_tool, seat_px, sidebar_button)
from sidebar_check import pixels, require, words

TITLES = {"Atlas", "Birch", "Cedar", "Delta", "Amber"}
SELECTED = (71, 207, 255)
BLUE = (55, 173, 255)
RETIRED = re.compile(r"tab (\d+) unloaded: retired WebKit view and presenter target")
CTRL = ("ctrl",)
CONTAINER_PROFILE = '''[[container]]
id = "work"
name = "Work"
color = "orange"
icon = "briefcase"
'''


class DocumentServer(ThreadingHTTPServer):
    def __init__(self):
        self.loads = Counter()
        self.lock = Lock()
        self.release_reload = Event()
        self.release_reload.set()
        self.template = (seat.FIXTURES / "menu-document.html").read_text()
        super().__init__(("127.0.0.1", 0), partial(DocumentHandler, directory=seat.FIXTURES))

    def url(self, title):
        return f"http://127.0.0.1:{self.server_port}/document/{title}"

    def count(self, title):
        with self.lock:
            return self.loads[title]

    def load_document(self, title, session):
        with self.lock:
            self.loads[title] += 1
            count = self.loads[title]
        self.release_reload.wait(15)
        return (self.template.replace("{{title}}", title).replace("{{load}}", str(count))
                .replace("{{session}}", session).encode())


class DocumentHandler(seat.RangeHandler):
    def do_GET(self):
        title = self.path.removeprefix("/document/")
        if title not in TITLES or title == self.path:
            return super().do_GET()
        cookies = SimpleCookie(self.headers.get("Cookie", ""))
        session = "present" if "menu_probe" in cookies else "empty"
        body = self.server.load_document(title, session)
        self.send_response(200)
        if title == "Atlas":
            self.send_header("Set-Cookie", "menu_probe=present; Path=/; SameSite=Lax")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        return


class Probe:
    def __init__(self, private, server):
        self.seat = private
        self.server = server
        self.log_path = private.out / "app.log"
        self.anchor = None
        self.observations = {}

    def wait(self, name, predicate, timeout=8):
        deadline = time.monotonic() + timeout
        while True:
            image = self.seat.screenshot(name)
            result = predicate(image)
            if result is not None:
                self.observations[name] = result
                return result
            require(time.monotonic() < deadline, f"{name}: see {image} and {self.log_path}")
            time.sleep(.25)

    def page(self, heading):
        def visible(image):
            seen = ocr(image, DOCUMENT_CROP, 2)
            text = " ".join(word for word, _, _ in seen).lower()
            return text if heading.lower() in text else None
        return self.wait(f"page-{heading.replace(' ', '-').lower()}", visible)

    def session(self, value):
        text = f"Session {value}"
        self.wait(f"session-{value}", lambda image: next(iter(text_positions(image, text, DOCUMENT_SESSION_CROP, psm=7)), None))

    def row_words(self, image):
        left, top, width, height = TAB_TITLE_STRIP
        strips = [(left, top + index * height, width, height) for index in range(2)]
        entries = [entry for strip in strips for entry in words(image, strip, factor=3, psm=6)]
        return [entry for entry in entries if entry[0] in TITLES]

    def rows(self, *expected):
        def ordered(image):
            visible = sorted(self.row_words(image), key=lambda entry: entry[2])
            return visible if tuple(word for word, _, _ in visible) == expected else None
        return self.wait("rows-" + "-".join(expected), ordered)

    def row(self, title, occurrence=0):
        def locate(image):
            matches = [y for word, _, y in self.row_words(image) if word == title]
            return (SIDEBAR_WIDTH // 2, matches[occurrence]) if len(matches) > occurrence else None
        return tuple(self.wait(f"row-{title}-{occurrence}", locate))

    def navigate(self, title, new=False):
        if new:
            self.seat.key("t", CTRL)
        self.navigate_url(self.server.url(title))
        self.page(f"{title} document")

    def navigate_url(self, url):
        self.seat.key("l", CTRL)
        self.seat.type(url)
        self.seat.key("Return")

    def activate(self, title):
        self.seat.click(*self.row(title))
        self.seat.move(*PAGE_MIDDLE)  # Keep the tab tooltip clear of the document heading.
        self.page(f"{title} document")

    def context(self, at, first="Duplicate"):
        self.anchor = at
        self.seat.click(*at, button="right")
        self.menu_item(first)

    def menu_item(self, label, depth=0, occurrence=0):
        x = self.anchor[0] + MENU_WIDTH * depth
        def locate(image):
            box = menu_crop(image, x)
            if box is None:
                return None
            found = text_positions(image, label, box, psm=6)
            return found[occurrence] if len(found) > occurrence else None
        name = label.lower().replace(" ", "-")
        return tuple(self.wait(f"menu-{depth}-{name}-{occurrence}", locate))

    def choose(self, label, depth=0, occurrence=0):
        self.seat.click(*self.menu_item(label, depth, occurrence))
        self.no_menu(label)

    def submenu(self, label, depth=0):
        self.seat.move(*self.menu_item(label, depth))

    def tool(self, index, count=4):
        self.seat.click(*menu_tool(self.anchor, index, count))

    def no_menu(self, label):
        x, y = self.anchor
        def hidden(image):
            # Probe the dark top edge, not other gray sidebar controls.
            strip = pixels(image, (x + MENU_WIDTH - 30, y, 16, 2))
            shown = all(is_menu_top(top, below) for top, below in zip(strip[:16], strip[16:]))
            return None if shown else True
        self.wait(f"dismiss-{label}", hidden)

    def modified_click(self, title, modifier):
        self.modified_click_at(self.row(title), modifier)

    def modified_click_at(self, at, modifier):
        self.seat.move(*at)
        with ThreadPoolExecutor(max_workers=1) as pool:
            keys = pool.submit(self.seat.run, "wtype", "-k", "Shift_L", "-M", modifier, "-s", "700", "-m", modifier)
            time.sleep(.25)
            self.seat.click(*at)
            keys.result()

    def selected(self, title, expected):
        _, y = self.row(title)
        def matches(image):
            selected = SELECTED in pixels(image, (0, y - 12, SIDEBAR_WIDTH - 5, 26))
            return {"selected": selected} if selected == expected else None
        self.wait(f"selection-{title}-{expected}", matches)

    def paste(self, expected, timeout=3):
        # The clipboard offer reaches the seat asynchronously after the copy key.
        deadline = time.monotonic() + timeout
        while True:
            try:
                actual = self.seat.run("wl-paste", "--no-newline")
            except RuntimeError as error:
                actual = error
            if actual == expected or time.monotonic() >= deadline:
                break
            time.sleep(.1)
        require(actual == expected, f"clipboard: expected {expected!r}, got {actual!r}")
        self.observations["clipboard-" + str(len(self.observations))] = actual

    def expect_load(self, title, before):
        self.wait(f"fresh-{title}-{before}", lambda _: self.server.count(title) if self.server.count(title) > before else None)

    def engine_log(self):
        return self.log_path.read_text(errors="replace")

    def retired(self, offset, expected_ids):
        def seen(_):
            ids = [int(id) for id in RETIRED.findall(self.engine_log()[offset:])]
            return ids if ids == expected_ids else None
        self.wait(f"retired-{offset}", seen)

    def audio(self, offset, state):
        playing, muted = ("true" if value else "false" for value in state)
        expected = f"playing: {playing}, muted: {muted}"
        self.wait(f"audio-{offset}", lambda _: expected if expected in self.engine_log()[offset:] else None)


def ocr(image, box, factor=3):
    return sorted(words(image, box, factor=factor), key=lambda entry: (entry[2], entry[1]))


def menu_crop(image, x):
    strip = pixels(image, (x + MENU_WIDTH - 27, 0, 2, SCREEN_HEIGHT))
    rows = [strip[2*y:2*y+2] for y in range(SCREEN_HEIGHT)]
    top = next((y for y in range(SCREEN_HEIGHT - 1)
                if all(map(is_menu_top, rows[y], rows[y + 1]))), None)
    if top is None:
        return None
    # The dark edge below the plate is darker than any row, separator or hover.
    bottom = next((y for y in range(top + 26, SCREEN_HEIGHT)
                   if all(max(pixel) < 33 for pixel in rows[y])), SCREEN_HEIGHT)
    return (x + 6, top + 1, MENU_WIDTH - 10, bottom - top - 1)


def text_positions(image, label, box, *, psm=11):
    # OCR can close a narrow gap between two words.
    expected = "".join(label.lower().split())
    entries = sorted(words(image, box, factor=3, psm=psm), key=lambda entry: (entry[2], entry[1]))
    rows = []
    for word, x, y in entries:
        if not rows or abs(rows[-1][0][2] - y) > 5:
            rows.append([])
        rows[-1].append((word.lower(), x, y))
    positions = []
    for row in rows:
        row.sort(key=lambda entry: entry[1])
        for index, (_, x, y) in enumerate(row):
            ends = range(index + 1, len(row) + 1)
            if any("".join(item[0] for item in row[index:end]) == expected for end in ends):
                positions.append((x + 3, y))
    return positions


def check_dismissal(probe):
    _, row_y = probe.row("Atlas")
    at = (48, row_y)
    probe.anchor = at
    probe.seat.move(*at)
    probe.seat._pointer("down right")
    probe.no_menu("right-button-held")
    probe.seat._pointer("up right")
    probe.menu_item("Duplicate")
    probe.page("Birch document")
    x, y = probe.anchor
    opened = probe.seat.screenshot("menu-at-pointer")
    require(is_menu_face(pixels(opened, (x + MENU_WIDTH - 9, y + 9, 1, 1))[0]), "menu right edge is not at the cursor offset")
    probe.seat.key("Escape")
    probe.no_menu("Duplicate")
    probe.context(at)
    poke = probe.wait("page-poke", lambda image: next(iter(text_positions(image, "Poke document", (PAGE_X, PAGE_Y, 500, 270))), None))
    probe.seat.click(*poke)
    probe.no_menu("Duplicate")
    probe.page("Poke document")
    probe.rows("Birch", "Atlas")


def check_selection_clipboard(probe):
    urls = "\n".join(probe.server.url(title) for title in ("Birch", "Atlas"))
    probe.modified_click("Atlas", "ctrl")
    probe.selected("Atlas", True)
    probe.modified_click("Birch", "ctrl")
    probe.context(probe.row("Atlas"))
    probe.choose("Copy URLs")
    probe.paste(urls)
    bookmark_selection(probe)
    probe.modified_click("Atlas", "ctrl")
    probe.selected("Atlas", False)
    probe.seat.key("Escape")
    probe.selected("Birch", False)
    probe.modified_click("Atlas", "shift")
    probe.context(probe.row("Birch"))
    probe.choose("Copy URLs")
    probe.paste(urls)
    probe.activate("Birch")
    probe.selected("Atlas", False)
    before = probe.server.count("Birch")
    probe.context(probe.row("Birch"))
    probe.tool(2)
    probe.expect_load("Birch", before)


def bookmark_selection(probe):
    probe.context(probe.row("Atlas"))
    anchor = menu_tool(probe.anchor, 3, 4)
    probe.tool(3)
    left, top, right, bottom = bookmark_popup(anchor, editor=True)
    bounds = (left, top, right - left, bottom - top)
    probe.wait("bookmark-folder-picker", lambda image: next(iter(
        text_positions(image, "Save tabs as bookmarks", bounds, psm=6)), None))
    probe.seat.key("Return")
    path = probe.seat.out / "data/browser/bookmarks.json"
    def bookmarks(_):
        if not path.is_file():
            return None
        saved = [node["url"] for node in json.loads(path.read_text())["nodes"] if node["url"]]
        expected = [probe.server.url(title) for title in ("Birch", "Atlas")]
        return saved if saved == expected else None
    probe.wait("bookmark-selection", bookmarks)


def check_rename_duplicate(probe):
    probe.context(probe.row("Atlas"))
    probe.choose("Edit title")
    probe.seat.type("Amber")
    probe.seat.key("Return")
    probe.rows("Birch", "Amber")
    probe.seat.click(*probe.row("Amber"))
    probe.navigate("Cedar")
    probe.rows("Birch", "Amber")
    count = probe.server.count("Cedar")
    probe.context(probe.row("Amber"))
    probe.choose("Duplicate")
    probe.rows("Birch", "Amber", "Amber")
    probe.expect_load("Cedar", count)
    probe.session("present")
    clear_custom_title(probe, "Amber", occurrence=1)
    probe.rows("Birch", "Amber", "Cedar")
    clear_custom_title(probe, "Amber")
    probe.rows("Birch", "Cedar", "Cedar")


def clear_custom_title(probe, title, occurrence=0):
    probe.context(probe.row(title, occurrence))
    probe.choose("Edit title")
    probe.seat.key("a", CTRL)
    probe.seat.key("BackSpace")
    probe.seat.key("Return")


def rows_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    check_dismissal(probe)
    check_selection_clipboard(probe)
    check_rename_duplicate(probe)
    check_pinned_selection(probe)


def optional_rows_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    probe.context(probe.row("Atlas"))
    probe.submenu("Set color")
    probe.choose("Blue", depth=1)
    _, y = probe.row("Atlas")
    probe.wait("color-mark", lambda image: True if BLUE in pixels(image, (0, y - 8, 7, 20)) else None)
    probe.modified_click("Atlas", "shift")
    probe.context(probe.row("Birch"))
    probe.choose("Copy titles")
    probe.paste("Birch\nAtlas")


def check_pinned_selection(probe):
    for title in ("Birch", "Cedar"):
        probe.context(probe.row(title))
        probe.choose("Pin")
    probe.modified_click_at(FIRST_PINNED_TILE, "ctrl")
    probe.modified_click_at(SECOND_PINNED_TILE, "shift")
    probe.context(FIRST_PINNED_TILE)
    probe.choose("Copy URLs")
    probe.paste("\n".join(probe.server.url(title) for title in ("Birch", "Cedar")))


def new_child(probe, parent, child):
    probe.activate(parent)
    image = probe.seat.screenshot("before-child")
    last = max(y for _, _, y in probe.row_words(image))
    probe.seat.click(SIDEBAR_WIDTH // 2, last + TAB_PITCH, button="middle")
    probe.navigate(child)


def tree_case(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    probe.navigate("Cedar", new=True)
    original = probe.rows("Cedar", "Atlas", "Birch")
    require(original[2][1] > original[1][1] + 6, "child was not indented")
    probe.context(probe.row("Atlas"))
    probe.choose("Flatten")
    flat = probe.rows("Cedar", "Atlas", "Birch")
    require(abs(flat[2][1] - flat[1][1]) < 3, "Flatten did not lift the child")
    check_sort_orders(probe)
    probe.modified_click("Atlas", "ctrl")
    probe.modified_click("Birch", "ctrl")
    probe.context(probe.row("Atlas"))
    probe.choose("Group")
    group_modal = (SCREEN_WIDTH // 2 - 180, SCREEN_HEIGHT // 2 - 120, 360, 240)
    probe.wait("new-tab-group-cancel", lambda image: next(iter(text_positions(image, "New tab group", group_modal)), None))
    probe.seat.key("Escape")
    probe.rows("Atlas", "Birch", "Cedar")
    probe.context(probe.row("Atlas"))
    probe.choose("Group")
    probe.wait("new-tab-group-create", lambda image: next(iter(text_positions(image, "New tab group", group_modal)), None))
    probe.seat.type("Reading group")
    probe.seat.key("Return")
    probe.page("Cedar document")
    sidebar_rows = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 4 * TAB_PITCH)
    group = probe.wait("group-row", lambda image: next(iter(text_positions(image, "Reading group", sidebar_rows, psm=6)), None))
    probe.seat.click(*group)
    probe.page("Tab group")
    probe.wait("new-group-custom-title", lambda image: next(iter(text_positions(image, "Reading group", GROUP_CROP)), None))
    group_grid = (GROUP_CROP[0], GROUP_CROP[1], GROUP_CROP[2] * 3, GROUP_CROP[3])
    birch = probe.wait("group-grid-tiles", lambda image: next(iter(text_positions(image, "Birch", group_grid)), None))
    probe.seat.click(group_grid[0] + 35, birch[1])
    probe.page("Atlas document")
    probe.context(probe.row("Cedar"))
    probe.submenu("Move to")
    probe.choose("Reddit", depth=1)
    probe.rows("Atlas", "Birch")
    probe.seat.click(*sidebar_button(1))
    probe.rows("Cedar")
    probe.page("Cedar document")
    probe.session("present")


def flat_toggle_case(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    original = probe.rows("Atlas", "Birch")
    require(original[1][1] - original[0][1] >= 6, "the fixture must start as a nested branch")
    probe.seat.click(*SETTINGS_BUTTON)
    probe.seat.click(*CONFIG_FILTER)
    probe.seat.type("tabs.tree")
    prefs = probe.seat.out / "config/browser/prefs.toml"

    def toggle(expected):
        probe.seat.click(*CONFIG_ROW_ACTION)
        probe.wait(f"tree-pref-{expected}", lambda _: True if tomllib.loads(prefs.read_text()).get("tabs.tree", True) == expected else None)
        def layout(image):
            positions = {title: x for title, x, _ in probe.row_words(image)}
            if not {"Atlas", "Birch"}.issubset(positions):
                return None
            nested = positions["Birch"] - positions["Atlas"] >= 6
            return positions if nested == expected else None
        probe.wait(f"tree-layout-{expected}", layout)

    toggle(False)
    toggle(True)


def group_batch_close_case(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    probe.navigate("Cedar", new=True)
    new_child(probe, "Cedar", "Delta")
    probe.activate("Cedar")
    probe.modified_click("Atlas", "ctrl")
    probe.modified_click("Cedar", "ctrl")
    probe.context(probe.row("Cedar"))
    probe.choose("Close")
    probe.page("Tab group")
    probe.wait("delta-in-active-replacement", lambda image: next(iter(text_positions(image, "Delta", GROUP_CROP)), None))
    probe.seat.click(*probe.row("Atlas"))
    probe.page("Tab group")
    probe.wait("birch-in-other-replacement", lambda image: next(iter(text_positions(image, "Birch", GROUP_CROP)), None))


def check_sort_orders(probe):
    ascending = ("Atlas", "Birch", "Cedar")
    descending = ascending[::-1]
    for key, occurrence, order in [
        ("Title", 0, ascending), ("Access time", 1, descending),
        ("URL", 0, ascending), ("URL", 1, descending),
        ("Access time", 0, ascending), ("Title", 1, descending),
        ("Title", 0, ascending),
    ]:
        probe.context(probe.row("Atlas"))
        probe.submenu("Sort")
        # The first two matching rows are the recursive actions, shown disabled for a leaf.
        probe.choose(key, depth=1, occurrence=occurrence + 2)
        probe.rows(*order)


def unload_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch")
    probe.navigate("Cedar", new=True)
    probe.activate("Birch")
    before = probe.server.count("Birch")
    offset = len(probe.engine_log())
    probe.context(probe.row("Birch"))
    probe.choose("Unload")
    probe.retired(offset, [0])
    probe.page("Cedar document")
    check_dimmed(probe)
    probe.activate("Birch")
    probe.expect_load("Birch", before)
    probe.seat.key("Left", ("alt",))
    probe.page("Atlas document")
    probe.seat.key("Right", ("alt",))
    probe.page("Birch document")
    probe.seat.key("Left", ("alt",))
    probe.page("Atlas document")
    check_pinned(probe)
    check_multi_unload_close(probe)


def check_dimmed(probe):
    _, y = probe.row("Birch")
    def measure(image):
        title = max(max(rgb) for rgb in pixels(image, (26, y - 6, 45, 13)))
        icon, = pixels(image, (16, y, 1, 1))
        dimmed_magenta = 105 < icon[0] < 160 and 100 < icon[2] < 145 and icon[1] < 30
        return {"title_peak": title, "favicon": icon} if 110 < title < 160 and dimmed_magenta else None
    probe.wait("discarded-title-dimmed", measure)


def check_default_tab_menu_omissions(probe, name, copy_label):
    probe.menu_item(copy_label)
    image = probe.seat.screenshot(name)
    bounds = menu_crop(image, probe.anchor[0])
    require(bounds is not None, f"{name}: no menu found in {image}")
    for label in ("Set color", "Group", "Flatten", "Copy title", "Copy titles"):
        require(not text_positions(image, label, bounds, psm=6), f"{name}: found {label} in {image}")


def check_pinned(probe):
    probe.context(probe.row("Atlas"))
    probe.choose("Pin")
    probe.rows("Cedar")
    offset = len(probe.engine_log())
    probe.context(FIRST_PINNED_TILE)
    check_default_tab_menu_omissions(probe, "pinned-default-tab-menu", "Copy URL")
    probe.choose("Unload")
    probe.retired(offset, [0])
    probe.page("Cedar document")
    probe.seat.click(*FIRST_PINNED_TILE)
    probe.page("Atlas document")
    probe.context(FIRST_PINNED_TILE)
    probe.choose("Unpin")
    probe.rows("Atlas", "Cedar")
    probe.context(probe.row("Atlas"))
    probe.choose("Pin")
    probe.context(FIRST_PINNED_TILE)
    probe.choose("Close")
    probe.rows("Cedar")


def check_multi_unload_close(probe):
    probe.navigate("Atlas", new=True)
    probe.navigate("Birch", new=True)
    probe.activate("Cedar")
    probe.modified_click("Atlas", "ctrl")
    probe.modified_click("Birch", "ctrl")
    offset = len(probe.engine_log())
    probe.context(probe.row("Birch"))
    check_default_tab_menu_omissions(probe, "selected-default-tab-menu", "Copy URLs")
    probe.choose("Unload")
    probe.retired(offset, [3, 2])
    probe.page("Cedar document")
    probe.context(probe.row("Birch"))
    probe.choose("Close")
    probe.rows("Cedar")
    probe.context(probe.row("Cedar"))
    probe.tool(0)
    probe.rows("Birch", "Cedar")
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Birch document")
    probe.session("present")
    probe.context(probe.row("Cedar"))
    probe.tool(0)
    probe.rows("Birch", "Atlas", "Cedar")
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Atlas document")


def shortcut_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    probe.navigate("Cedar", new=True)
    sequence = [("2", CTRL, "Birch"), ("9", CTRL, "Atlas"), ("Tab", CTRL, "Cedar"),
                ("Tab", ("ctrl", "shift"), "Atlas"), ("Next", CTRL, "Cedar"),
                ("Prior", CTRL, "Atlas"), ("1", CTRL, "Cedar")]
    for key, modifiers, expected in sequence:
        probe.seat.key(key, modifiers)
        probe.page(f"{expected} document")
    probe.seat.key("w", CTRL)
    probe.rows("Birch", "Atlas")
    probe.page("Birch document")
    probe.seat.key("t", ("ctrl", "shift"))
    probe.rows("Cedar", "Birch", "Atlas")
    probe.page("Cedar document")


def undo_history_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    probe.navigate("Cedar")
    probe.navigate("Delta")
    offset = len(probe.engine_log())
    probe.seat.key("Left", ("alt",))
    probe.page("Cedar document")
    probe.wait("session-snapshot-before-close", lambda _: "SessionHistory" if
               "SessionHistory { tab: 1 }" in probe.engine_log()[offset:] else None)
    probe.seat.key("w", CTRL)
    probe.page("Atlas document")
    probe.context(probe.row("Atlas"))
    probe.tool(0)
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Cedar document")
    probe.seat.key("Left", ("alt",))
    probe.page("Birch document")
    probe.seat.key("Right", ("alt",))
    probe.page("Cedar document")
    probe.seat.key("Right", ("alt",))
    probe.page("Delta document")
    probe.context(probe.row("Delta"))
    probe.choose("Duplicate")
    probe.rows("Delta", "Delta", "Atlas")
    probe.seat.click(*probe.row("Delta", 1))
    probe.seat.move(*PAGE_MIDDLE)
    probe.seat.key("Left", ("alt",))
    probe.page("Cedar document")
    probe.seat.key("Right", ("alt",))
    probe.page("Delta document")


def panel_context(probe, at=PANEL_TABS):
    probe.context(at, first="Select all tabs")


def panel_case(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    probe.navigate("Cedar", new=True)
    panel_context(probe)
    probe.choose("Collapse inactive branches")
    probe.rows("Cedar", "Atlas")
    panel_context(probe)
    probe.choose("Select all tabs")
    probe.context(probe.row("Cedar"))
    probe.choose("Copy URLs")
    probe.paste("\n".join(probe.server.url(title) for title in ("Cedar", "Atlas", "Birch")))
    probe.seat.key("Escape")
    panel_context(probe)
    probe.submenu("Sort all")
    probe.choose("Title", depth=1)
    probe.rows("Atlas", "Cedar")
    panel_reload_and_dedupe(probe)
    panel_hide_unload_close(probe)


def panel_reload_and_dedupe(probe):
    before = probe.server.count("Cedar")
    panel_context(probe)
    probe.tool(2, count=4)
    probe.expect_load("Cedar", before)
    probe.context(probe.row("Cedar"))
    probe.choose("Duplicate")
    probe.rows("Atlas", "Cedar", "Cedar")
    panel_context(probe)
    probe.choose("Close duplicates")
    probe.rows("Atlas", "Cedar")
    panel_context(probe)
    probe.tool(0, count=4)
    probe.rows("Atlas", "Cedar", "Cedar")


def panel_hide_unload_close(probe):
    probe.context(probe.row("Cedar"))
    probe.submenu("Move to")
    probe.choose("Reddit", depth=1)
    offset = len(probe.engine_log())
    panel_context(probe)
    probe.tool(3, count=4)
    probe.retired(offset, [0, 1, 4])
    probe.page("Cedar document")
    panel_context(probe)
    probe.choose("Hide panel")
    probe.rows("Cedar")
    show_tabs_panel(probe)
    probe.rows("Atlas", "Cedar")
    panel_context(probe)
    probe.choose("Close tabs")
    warning_area = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 80)
    confirm = probe.wait("close-hidden-tabs-warning", lambda image: next(iter(text_positions(image, "Close tabs", warning_area)), None))
    probe.seat.click(*confirm)
    probe.rows("Cedar")
    probe.page("Cedar document")
    show_tabs_panel(probe)
    probe.rows()


def show_tabs_panel(probe):
    probe.seat.click(*sidebar_button(1))
    box = (0, TAB_LIST_TOP - 2, SIDEBAR_WIDTH, 150)
    found = probe.wait("hidden-tabs-panel", lambda image: next(iter(text_positions(image, "Tabs", box)), None))
    probe.seat.click(*found)


def audio_case(probe):
    url = f"http://127.0.0.1:{probe.server.server_port}/audio.html"
    probe.navigate_url(url)
    probe.page("Audio ready")
    start = probe.wait("audio-start", lambda image: next(iter(text_positions(image, "Start tone", (PAGE_X, PAGE_Y, 650, 250))), None))
    offset = len(probe.engine_log())
    probe.seat.click(*start)
    probe.page("Audio running")
    probe.audio(offset, (True, False))
    panel_context(probe)
    offset = len(probe.engine_log())
    probe.tool(1, count=4)
    probe.audio(offset, (True, True))
    row = probe.wait("audio-row", lambda image: next(iter(text_positions(image, "Audio Probe", (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 90))), None))
    probe.context(row)
    offset = len(probe.engine_log())
    probe.tool(1)
    probe.audio(offset, (True, False))
    probe.context(row)
    offset = len(probe.engine_log())
    probe.tool(1)
    probe.audio(offset, (True, True))
    probe.context(row)
    offset = len(probe.engine_log())
    probe.seat.click(*probe.menu_item("Unload"))
    probe.menu_item("Unload")
    probe.seat.key("Escape")
    probe.no_menu("last-tab-stays-live")
    probe.page("Audio running")
    probe.retired(offset, [])


def deferred_page_link_case(probe):
    probe.navigate_url(probe.server.url("Atlas") + "#deferred")
    probe.page("Atlas document")
    probe.session("empty")
    probe.context(probe.row("Atlas"))
    probe.submenu("Move to")
    probe.choose("Reddit", depth=1)
    probe.seat.key("b", ("alt", "shift"))
    probe.rows("Atlas")
    link = probe.wait("link-to-birch", lambda image: next(iter(
        text_positions(image, "Birch", (PAGE_X + 225, PAGE_Y + 185, 180, 60), psm=7)), None))
    before = probe.server.count("Birch")
    probe.seat.click(*link, button="middle")
    probe.page("Atlas document")
    probe.activate("Birch")
    probe.session("empty")
    require(probe.server.count("Birch") == before + 1, "page link made more than one initial request")


def set_birch_container(probe, label, container):
    offset = len(probe.engine_log())
    before = probe.server.count("Birch")
    probe.context(probe.row("Birch"))
    probe.submenu("Reopen in")
    probe.choose(label, depth=1)
    expected = f"ContainerChanged {{ tab: 1, container: {container} }}"
    probe.wait(f"reopen-{label}-{before}", lambda _: expected if expected in probe.engine_log()[offset:] else None)
    probe.expect_load("Birch", before)
    return before


def containers_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    probe.session("present")
    set_birch_container(probe, "Work", 'Some("work")')
    probe.session("empty")
    probe.rows("Birch", "Atlas")
    set_birch_container(probe, "No container", "None")
    probe.session("present")
    offset = len(probe.engine_log())
    probe.context(probe.row("Birch"))
    probe.choose("Unload")
    probe.retired(offset, [1])
    before = set_birch_container(probe, "Work", 'Some("work")')
    probe.page("Atlas document")
    probe.activate("Birch")
    probe.session("empty")
    require(probe.server.count("Birch") == before + 1, "reopening an unloaded tab requested Birch more than once")
    create_reopen_container(probe)


def create_reopen_container(probe):
    probe.context(probe.row("Birch"))
    probe.submenu("Reopen in")
    offset = len(probe.engine_log())
    # "New private window" comes first; the second "New" is "New container…".
    probe.choose("New", depth=1, occurrence=1)
    editor = (0, 0, SIDEBAR_WIDTH + seat_px(80), SCREEN_HEIGHT)
    probe.wait("new-container-editor", lambda image: next(iter(text_positions(image, "Container name", editor)), None))
    probe.seat.type("Reading")
    create = probe.wait("new-container-create", lambda image: next(iter(text_positions(image, "Create", editor)), None))
    probe.seat.click(*create)
    probe.seat.move(*PAGE_MIDDLE)
    probe.wait("reopened-in-created-container", lambda _: "identity-1" if
               'ContainerChanged { tab: 1, container: Some("identity-1") }' in probe.engine_log()[offset:] else None)
    probe.rows("Birch", "Atlas")
    probe.session("empty")


def scale_case(probe):
    probe.navigate("Atlas")
    _, y = probe.row("Atlas")
    x = seat_px(100)
    probe.context((x, y))
    # These labels start with the same word, so OCR measures matching glyph bounds.
    _, urls_y = probe.menu_item("Copy URL")
    _, titles_y = probe.menu_item("Copy title")
    pitch = titles_y - urls_y
    require(abs(pitch - MENU_ROW_HEIGHT) <= 1, f"text scale {TEXT_SCALE}: menu pitch {pitch}, expected {MENU_ROW_HEIGHT}")
    image = probe.seat.screenshot("scaled-menu")
    inner, *_, shadow = pixels(image, (x + MENU_WIDTH - 4, urls_y, 5, 1))
    require(is_menu_face(inner) and not is_menu_face(shadow), f"menu right edge not at {x + MENU_WIDTH}")
    probe.observations["scaled-menu"] = {"text_scale": TEXT_SCALE, "row_pitch": pitch, "width": MENU_WIDTH}
    probe.seat.key("Escape")
    probe.no_menu("scaled-menu")


def custom_layout_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    probe.context(probe.row("Birch"), first="Actions")
    probe.submenu("Actions")
    probe.submenu("Copy with template", depth=1)
    probe.choose("Markdown", depth=2)
    probe.paste(f"[Birch]({probe.server.url('Birch')})")
    probe.context(probe.row("Atlas"), first="Actions")
    probe.choose("Paste tabs")
    probe.rows("Birch", "Atlas", "Birch")
    probe.seat.click(*probe.row("Birch", 1))
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Birch document")
    probe.session("present")
    offset = len(probe.engine_log())
    probe.context(probe.row("Birch", 1), first="Actions")
    probe.choose("Clear site cookies")
    probe.wait("cleared-tab-site-cookies", lambda _: True if "Cleared cookies for" in probe.engine_log()[offset:] else None)
    probe.seat.key("r", CTRL)
    probe.session("empty")


def copy_in_container_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch")
    probe.session("present")
    probe.context(probe.row("Birch"), first="Open copy in container")
    probe.submenu("Open copy in container")
    probe.menu_item("Work", depth=1)
    image = probe.seat.screenshot("open-copy-destinations")
    bounds = menu_crop(image, probe.anchor[0] + MENU_WIDTH)
    require(bounds and not text_positions(image, "No container", bounds, psm=6), "source container was offered as a destination")
    probe.choose("Work", depth=1)
    probe.rows("Birch", "Birch")
    probe.session("empty")
    probe.seat.click(*probe.row("Birch", 0))
    probe.session("present")


def metadata_batch_case(probe):
    probe.navigate_url(probe.server.url("Atlas") + "#metadata")
    probe.page("Atlas document")
    # Let the navigation's initial metadata batch finish before the first change.
    time.sleep(2.5)
    area = (PAGE_X + 225, PAGE_Y + 188, 180, 55)
    button = probe.wait("change-document-titles", lambda image: next(iter(text_positions(image, "Change titles", area, psm=7)), None))
    start = time.monotonic()
    probe.seat.click(*button)
    row_has = lambda image, title: next((entry for entry in probe.row_words(image) if entry[0] == title), None)
    probe.wait("first-title-is-immediate", lambda image: row_has(image, "Birch"), timeout=1.25)
    remaining = 3.2 - (time.monotonic() - start)
    probe.wait("last-title-applies-at-original-deadline", lambda image: row_has(image, "Delta"), timeout=remaining)


def visual_editor_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    probe.context(probe.row("Atlas"), first="Edit menu layout...")
    probe.choose("Edit menu layout...")
    region = (PAGE_X, PAGE_Y, SCREEN_WIDTH - PAGE_X, SCREEN_HEIGHT - PAGE_Y)

    def click(label):
        at = probe.wait(f"editor-{label}", lambda image: next(iter(text_positions(image, label, region)), None))
        probe.seat.click(*at)

    click("duplicate")
    click("Remove")
    save_area = (SIDEBAR_WIDTH + 22, SCREEN_HEIGHT - 47, 86, 27)
    save = probe.wait("save-menu-layout", lambda image: next(iter(text_positions(image, "Save layout", save_area, psm=7)), None))
    probe.seat.click(*save)
    probe.activate("Atlas")
    probe.context(probe.row("Atlas"), first="Close")
    image = probe.seat.screenshot("edited-tab-menu")
    bounds = menu_crop(image, probe.anchor[0])
    require(bounds and not text_positions(image, "Duplicate", bounds, psm=6), "removed action is still in the live menu")


def pinned_title_case(probe):
    probe.navigate("Atlas")
    probe.context(probe.row("Atlas"))
    probe.choose("Pin")
    probe.context(FIRST_PINNED_TILE, first="Edit title")
    probe.choose("Edit title")
    probe.seat.type("Reading pin")
    probe.seat.key("Return")
    region = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 2 * TAB_PITCH)
    probe.wait("renamed-pin", lambda image: next(iter(text_positions(image, "Reading pin", region, psm=6)), None))
    probe.page("Atlas document")


def pinned_slots_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    for title in ("Atlas", "Birch"):
        probe.context(probe.row(title))
        probe.choose("Pin")
    before_first = (FIRST_PINNED_TILE[0] - seat_px(6), FIRST_PINNED_TILE[1])
    probe.seat.drag(SECOND_PINNED_TILE, before_first)
    probe.seat.click(*FIRST_PINNED_TILE)
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Birch document")
    probe.navigate("Cedar", new=True)
    after_first = (FIRST_PINNED_TILE[0] + seat_px(6), FIRST_PINNED_TILE[1])
    probe.seat.drag(probe.row("Cedar"), after_first)
    probe.seat.click(*SECOND_PINNED_TILE)
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Cedar document")


def selected_drag_case(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    probe.seat.click(STYLE["MARGIN"] + STYLE["TAB_PADDING"] + STYLE["FAVICON"] // 2,
                     TAB_LIST_TOP + STYLE["TAB_HEIGHT"] // 2)
    probe.seat.move(*PAGE_MIDDLE)
    probe.rows("Atlas")
    probe.navigate("Cedar", new=True)
    probe.navigate("Delta", new=True)
    probe.rows("Delta", "Cedar", "Atlas")
    probe.modified_click("Cedar", "ctrl")
    probe.modified_click("Atlas", "ctrl")
    probe.selected("Cedar", True)
    probe.selected("Atlas", True)
    drag_selected_before_first_row(probe, "Cedar")
    probe.rows("Cedar", "Atlas", "Delta")


def drag_selected_before_first_row(probe, source):
    x, y = probe.row(source)
    probe.seat.move(x, y)
    probe.seat._pointer("down left")
    try:
        probe.seat.move(x + seat_px(80), y)
        preview = (seat_px(3), y - seat_px(9), seat_px(52), seat_px(22))
        probe.wait("selected-drag-preview", lambda image:
                   next(iter(text_positions(image, "3 tabs", preview, psm=7)), None))
        # The preview covers the name. The first row starts below the drag-only pin strip.
        probe.seat.move(x, TAB_LIST_TOP + TAB_PITCH + seat_px(4))
    finally:
        probe.seat._pointer("up left")
    probe.seat.move(*PAGE_MIDDLE)


def close_unloaded_successor_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Birch", new=True)
    probe.navigate("Cedar", new=True)
    probe.context(probe.row("Cedar"))
    probe.submenu("Move to")
    probe.choose("Reddit", depth=1)
    probe.seat.click(*sidebar_button(0))
    probe.activate("Birch")
    before = probe.server.count("Atlas")
    probe.context(probe.row("Atlas"))
    probe.choose("Unload")
    probe.context(probe.row("Birch"))
    probe.choose("Close")
    probe.page("Atlas document")
    probe.expect_load("Atlas", before)


def branch_close_case(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    probe.navigate("Cedar", new=True)
    close_x = SIDEBAR_WIDTH - STYLE["MARGIN"] - STYLE["TAB_HEIGHT"] // 2
    probe.anchor = close_x, probe.row("Atlas")[1]
    probe.seat.click(*probe.anchor, button="right")
    probe.rows("Cedar")
    probe.no_menu("right-close-control")


def folded_unload_case(probe):
    probe.navigate("Atlas")
    new_child(probe, "Atlas", "Birch")
    probe.seat.click(*probe.row("Atlas"))
    probe.page("Atlas document")
    probe.seat.move(*PAGE_MIDDLE)
    offset = len(probe.engine_log())
    x = STYLE["MARGIN"] + STYLE["TAB_PADDING"] + STYLE["FAVICON"] // 2
    y = TAB_LIST_TOP + STYLE["TAB_HEIGHT"] // 2
    child = (seat_px(30), TAB_LIST_TOP + TAB_PITCH, seat_px(90), STYLE["TAB_HEIGHT"])
    def find_child(image):
        return text_positions(image, "Birch", child, psm=7) or None

    probe.wait("before-fold-birch-visible", find_child)
    probe.seat.click(x, y)
    probe.seat.move(*PAGE_MIDDLE)
    probe.wait("after-fold-birch-hidden", lambda image: True if not find_child(image) else None)
    probe.retired(offset, [1])
    probe.seat.click(x, y)
    probe.seat.move(*PAGE_MIDDLE)
    probe.wait("after-expand-birch-visible", find_child)
    probe.activate("Birch")


def move_active_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Cedar", new=True)
    probe.context(probe.row("Cedar"))
    probe.submenu("Move to")
    probe.choose("Reddit", depth=1)
    probe.rows("Atlas")
    probe.seat.move(*PAGE_MIDDLE)
    probe.page("Cedar document")
    probe.seat.click(*sidebar_button(1))
    probe.rows("Cedar")


def tear_off_case(probe):
    probe.navigate("Atlas")
    probe.navigate("Cedar", new=True)
    probe.seat.drag(probe.row("Atlas"), PAGE_MIDDLE, steps=4)
    expect_window_titles(probe, "short-drag-kept-one-window", "Cedar")
    probe.seat.move(*PAGE_MIDDLE)
    probe.seat.drag(probe.row("Atlas"), PAGE_MIDDLE, steps=40)
    expect_window_titles(probe, "tear-off-moved-tab-to-new-window", "Atlas", "Cedar")


def expect_window_titles(probe, label, *pages):
    expected = sorted(f"Seat Tabs: {page} — Tabs — Browser" for page in pages)

    def matching_windows(_):
        windows = json.loads(probe.seat.run("niri", "msg", "--json", "windows"))
        names = sorted(item["title"] for item in windows if item["app_id"] == "browser")
        return names if names == expected else None

    probe.wait(label, matching_windows)


def reload_limit_case(probe):
    titles = ("Atlas", "Birch", "Cedar")
    for index, title in enumerate(titles):
        probe.navigate(title, new=index > 0)
    before = sum(probe.server.count(title) for title in titles)
    probe.server.release_reload.clear()
    try:
        panel_context(probe)
        probe.tool(2)
        probe.wait("exactly-one-reload-in-flight", lambda _: True if
                   sum(probe.server.count(title) for title in titles) == before + 1 else None)
        stop = probe.wait("reload-progress-stop", lambda image: next(iter(
            text_positions(image, "Stop", NOTICE_REGION)), None))
        require(sum(probe.server.count(title) for title in titles) == before + 1,
                "another reload started while the first request was held")
        probe.seat.click(*stop)
    finally:
        probe.server.release_reload.set()
    probe.wait("reload-progress-closed", lambda image: True if not text_positions(image, "Stop", NOTICE_REGION) else None)
    probe.page("Cedar document")
    require(sum(probe.server.count(title) for title in titles) == before + 1,
            "stopped progress still started a queued reload")


CASES = {"rows": rows_case, "optional_rows": optional_rows_case, "tree": tree_case, "unload": unload_case,
         "shortcuts": shortcut_case, "panel": panel_case, "audio": audio_case,
         "containers": containers_case, "undo_history": undo_history_case,
         "custom_layout": custom_layout_case, "visual_editor": visual_editor_case,
         "metadata_batch": metadata_batch_case, "copy_in_container": copy_in_container_case,
         "pinned_slots": pinned_slots_case, "pinned_title": pinned_title_case,
         "group_batch_close": group_batch_close_case, "flat_toggle": flat_toggle_case,
         "selected_drag": selected_drag_case, "branch_close": branch_close_case, "reload_limit": reload_limit_case,
         "close_unloaded_successor": close_unloaded_successor_case,
         "tear_off": tear_off_case, "folded_unload": folded_unload_case,
         "move_active": move_active_case, "scale": scale_case,
         "deferred_page_link": deferred_page_link_case}


# Only cases that exercise a custom layout or an optional action set this pref.
TAB_MENU_LAYOUTS = {
    "optional_rows": ["duplicate", "color", "copy_titles"],
    "tree": ["move", "sort_all", "duplicate", "flatten", "group"],
    "scale": ["tools", "duplicate", "copy_urls", "copy_titles"],
    "custom_layout": ["duplicate", {"name": "Actions", "items": ["copy_templates", "close_descendants"]},
                      "-", "paste", "clear_site_data", "pin", "unload", "close", "edit_layout"],
    "visual_editor": ["edit_layout", "duplicate", "pin", "close"],
    "copy_in_container": ["open_copy", "close"],
}


def run_case(out, binary, server, case):
    case_out = out / case
    case_out.mkdir(parents=True, exist_ok=True)
    config = case_out / "config/browser"
    config.mkdir(parents=True, exist_ok=True)
    # These cases use reverse creation order as their fixed input for selection,
    # sorting, shortcuts and undo. tree_check.py checks the default placement.
    prefs = ('"tabs.move_new_tab" = "start"\n'
             '"tabs.activate_last_on_panel_switch_loaded_only" = false\n'
             '"mouse.ctrlSelAct" = false\n')
    if case in TAB_MENU_LAYOUTS:
        prefs += f'"menu.tab_layout" = \'{json.dumps(TAB_MENU_LAYOUTS[case])}\'\n'
    if case == "custom_layout":
        prefs += '"menu.show_disabled" = false\n'
    if case == "deferred_page_link":
        prefs += ('"tabs.reopen_new_tab_in_container" = true\n'
                  '"panels.reddit.default_container" = "work"\n'
                  '"shortcuts.switch_to_panel_1" = "alt-shift-b"\n')
    if case == "close_unloaded_successor":
        prefs += '"tabs.activate_after_closing_stay_in_panel" = true\n'
    if case == "metadata_batch":
        prefs += '"tabs.update_delay" = 2400\n'
    if case == "pinned_title":
        prefs += '"tabs.pinned_list" = true\n'
    if case == "group_batch_close":
        prefs += '"tabs.auto_group_on_close" = true\n'
    if case == "reload_limit":
        prefs += '"tabs.reload_limit" = 1\n'
    if case == "tear_off":
        prefs += '"windows.mark_window" = true\n"windows.title_prefix" = "Seat %PN: "\n'
    if case == "folded_unload":
        prefs += ('"tabs.discard_folded" = true\n"tabs.discard_folded_delay" = 250\n'
                  '"tabs.discard_folded_delay_unit" = "ms"\n')
    (config / "prefs.toml").write_text(prefs)
    if case in {"containers", "copy_in_container", "deferred_page_link"}:
        (config / "containers.toml").write_text(CONTAINER_PROFILE)
    # An empty home has no Noctalia palette, so the accent is the built-in one.
    env = {"RUST_LOG": "browser=debug", "XDG_CACHE_HOME": str(case_out / "cache"), "HOME": str(case_out / "home")}
    with seat.Seat([str(binary)], case_out, scale=1, env=env) as private:
        probe = Probe(private, server)
        try:
            private.wait_for_window("browser", timeout=45)
            probe.wait("startup", lambda image: next(iter(text_positions(image, "New Tab", (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 45))), None))
            CASES[case](probe)
        finally:
            (case_out / "observations.json").write_text(json.dumps(probe.observations, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--case", action="append", choices=CASES)
    args = parser.parse_args()
    target = seat.TARGET.resolve() / "debug"
    binary = target / "browser"
    require(binary.is_file() and seat.VPOINTER.is_file(), f"build browser and vpointer in {target}")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            results = {}
            for case in args.case or (case for case in CASES if case != "scale"):
                try:
                    run_case(out, binary, server, case)
                    results[case] = "PASS"
                except (AssertionError, RuntimeError) as error:
                    results[case] = f"FAIL: {error}"
                print(f"{case}: {results[case]}", flush=True)
        finally:
            server.shutdown()
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    return not all(result == "PASS" for result in results.values())


if __name__ == "__main__":
    raise SystemExit(main())
