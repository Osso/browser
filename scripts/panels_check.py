"""Exercise editable panels in a private cage + nested niri seat.

Build `browser` and `vpointer` in CARGO_TARGET_DIR, then run from scripts/:
    python panels_check.py OUT
"""

import argparse
import json
import os
from pathlib import Path
from threading import Thread
import time
import tomllib

from layout import (BOTTOM_RECENT, DOCUMENT_CROP, NAV_HEIGHT, RECENT_ROWS, SCREEN_HEIGHT, SCREEN_WIDTH,
                    SIDEBAR_TOP, SIDEBAR_WIDTH, STYLE, TAB_LIST_TOP, TAB_PITCH, WINDOW_PICKER_REGION,
                    panel_nav_slot, seat_px)
from seat import Seat, write_text_scale
from sidebar_check import PARK, pixels, require
from tab_menu_check import CTRL, CONTAINER_PROFILE, DocumentServer, Probe, text_positions

MAIN_COLOR = (55, 173, 255)
REDDIT_COLOR = (192, 113, 252)
GREEN = (81, 205, 0)
ORANGE = (255, 159, 0)
ACCENT = (71, 207, 255)
EDITOR = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, SCREEN_HEIGHT - TAB_LIST_TOP)
ROWS = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 6 * TAB_PITCH)
PREFS = '''"sidebar.hide_empty_panels" = false
"sidebar.subpanel_bookmarks" = false
"sidebar.subpanel_history" = false
"sidebar.subpanel_recently_closed" = false
'''
NAV_PREFS = PREFS.replace('"sidebar.hide_empty_panels" = false\n', '').replace(
    '"sidebar.subpanel_recently_closed" = false\n', '') + '''
"sidebar.nav_layout" = "panels search collapse expand remute_audio_tabs"
'''


class Panels(Probe):
    def page(self, heading):
        self.seat.move(*PARK)
        return super().page(heading)

    def text_at(self, label, region=EDITOR, occurrence=0, *, psm=11):
        def locate(image):
            positions = text_positions(image, label, region, psm=psm)
            return positions[occurrence] if len(positions) > occurrence else None
        return self.wait(f"text-{label.replace(' ', '-')}-{occurrence}", locate)

    def press_text(self, label, region=EDITOR):
        self.seat.click(*self.text_at(label, region))

    def submit_editor(self):
        _, routing_y = self.text_at("Routing and drop rules")
        left = SIDEBAR_WIDTH * 3 // 5
        footer = (left, routing_y + seat_px(18), SIDEBAR_WIDTH - left, seat_px(46))
        self.seat.click(*self.select_chip(ACCENT, footer))

    def select_chip(self, color, region):
        def locate(image):
            x, y, width, _ = region
            matches = [(x + index % width, y + index // width)
                       for index, pixel in enumerate(pixels(image, region)) if pixel == color]
            if not matches:
                return None
            xs, ys = zip(*matches)
            return (min(xs) + max(xs)) // 2, (min(ys) + max(ys)) // 2
        return self.wait(f"chip-{color[0]}-{color[1]}-{region[1]}", locate)

    def nav_color(self, color, width=SIDEBAR_WIDTH):
        return self.select_chip(color, (0, SIDEBAR_TOP, width, NAV_HEIGHT))

    def edit_name(self, heading, name):
        self.text_at(heading)
        self.seat.key("a", CTRL)
        self.seat.type(name)

    def configure(self):
        _, icon_y = self.text_at("Icon")
        choice = STYLE["PANEL_CHOICE"]
        # Second icon (Books), first row, immediately below the label.
        self.seat.click(seat_px(10 + 4) + 3 * choice // 2, icon_y + choice)
        _, color_y = self.text_at("Color")
        self.seat.click(*self.select_chip(GREEN, (0, color_y, SIDEBAR_WIDTH, seat_px(62))))
        self.press_text("No container")
        self.text_at("Work")
        for flag in ("Lock panel", "Skip when cycling", "Keep a tab open"):
            self.press_text(flag)
        _, shortcut_y = self.text_at("New-tab shortcuts")
        self.seat.click(SIDEBAR_WIDTH // 2, shortcut_y + seat_px(24))
        self.seat.type(self.server.url("Atlas"))
        self.submit_editor()

    def wait_layout(self, prefs, label, matches):
        def observed(_):
            panels = read_panels(prefs)
            return [panel["name"] for panel in panels] if matches(panels) else None
        return self.wait(label, observed)

    def open_panel_menu(self, button, action):
        self.context(button, "Panel settings")
        if action == "Panel settings":
            self.modified_click_at(self.menu_item(action), "alt")
            self.no_menu(action)
        else:
            self.choose(action)

    def create_group_for(self, title, name):
        self.context(self.row(title), "Group")
        self.choose("Group")
        group_modal = (SCREEN_WIDTH // 2 - 180, SCREEN_HEIGHT // 2 - 120, 360, 240)
        self.text_at("New tab group", group_modal)
        self.seat.key("a", CTRL)
        self.seat.type(name)
        create_button = (SCREEN_WIDTH // 2 + 79, SCREEN_HEIGHT // 2 + 50, 64, 27)
        self.seat.click(*self.text_at("Create", create_button, psm=7))
        self.text_at(name, ROWS)


def read_panels(path):
    return tomllib.loads(path.read_text()).get("panel_layout", {}).get("panels", [])


def require_panel(path, name):
    return next(panel for panel in read_panels(path) if panel["name"] == name)


def configure_and_reorder(probe, prefs):
    probe.seat.click(*panel_nav_slot(4, 6))
    probe.edit_name("New panel", "Research")
    probe.configure()
    research = probe.nav_color(GREEN)
    saved = require_panel(prefs, "Research")
    require(saved["icon"] == "books" and saved["color"] == "green", saved)
    require(saved["default_container"] == "work", saved)
    flags = ("locked_panel", "skip_on_switching", "no_empty")
    require(all(saved[flag] for flag in flags), saved)
    probe.select_chip(ORANGE, ROWS)
    _, tab_y = probe.text_at("New Tab", ROWS)
    probe.seat.click(SIDEBAR_WIDTH - STYLE["NEW_TAB_BUTTON"] // 2, tab_y + TAB_PITCH)
    probe.page("Atlas document")
    probe.seat.click(*probe.text_at("New Tab", ROWS), button="middle")
    probe.wait("only-atlas-before-last-close", lambda image:
               True if not text_positions(image, "New Tab", ROWS) else None)
    probe.seat.click(*probe.row("Atlas"), button="middle")
    probe.text_at("New Tab", ROWS)
    probe.select_chip(ORANGE, ROWS)
    probe.open_panel_menu(research, "Panel settings")
    probe.edit_name("Panel settings", "Reference")
    probe.submit_editor()
    probe.wait_layout(prefs, "saved-rename", lambda panels: any(
        p["name"] == "Reference" and p["id"] == saved["id"] for p in panels))
    reddit = probe.nav_color(REDDIT_COLOR)
    require(research[0] > reddit[0], "precondition: new panel should start after Reddit")
    probe.seat.drag(research, reddit)
    probe.wait_layout(prefs, "saved-order", lambda panels:
                      [p["name"] for p in panels][:3] == ["Tabs", "Reference", "Reddit"])
    nav = (0, SIDEBAR_TOP, SIDEBAR_WIDTH, NAV_HEIGHT)
    probe.seat.move(*PARK)

    def moved_to_left(image):
        painted = pixels(image, nav)
        reference = [index % SIDEBAR_WIDTH for index, pixel in enumerate(painted) if pixel == GREEN]
        reddit = [index % SIDEBAR_WIDTH for index, pixel in enumerate(painted) if pixel == REDDIT_COLOR]
        return bool(reference and reddit and max(reference) < min(reddit)) or None

    probe.wait("nav-painted-in-new-order", moved_to_left)
    reference = probe.nav_color(GREEN)
    probe.seat.click(*reference)
    # Locking the sidebar does not also lock the browser's active page.
    probe.press_text("New Tab", ROWS)
    probe.navigate("Atlas")
    probe.row("Atlas")
    probe.seat.run("niri", "msg", "action", "close-window")
    probe.wait("clean-browser-exit", lambda _: True if "app exit status 0" in probe.engine_log() else None)
    return saved["id"]


def check_restart(probe, prefs, panel_id):
    probe.page("Atlas document")
    reference = probe.nav_color(GREEN)
    require(reference[0] < probe.nav_color(REDDIT_COLOR)[0], "restart lost panel order")
    probe.open_panel_menu(reference, "Panel settings")
    _, title_y = probe.text_at("Panel settings")
    name_row = (seat_px(8), title_y + seat_px(15), SIDEBAR_WIDTH - seat_px(16), seat_px(30))
    probe.text_at("Reference", name_row, psm=7)
    probe.text_at("Work")
    panel = require_panel(prefs, "Reference")
    require(panel["id"] == panel_id and panel["new_tab_buttons"] == [{"url": probe.server.url("Atlas")}], panel)
    probe.press_text("Cancel")
    probe.text_at("Atlas", ROWS)
    probe.select_chip(ORANGE, ROWS)


def create_and_remove(probe, prefs):
    tabs = probe.nav_color(MAIN_COLOR, seat_px(31))
    probe.open_panel_menu(tabs, "New panel")
    probe.edit_name("New panel", "Discard")
    probe.submit_editor()
    probe.navigate("Birch")
    probe.seat.key("t", ("ctrl",))
    probe.navigate("Delta")
    probe.open_panel_menu(panel_nav_slot(4, 7), "Remove panel")
    probe.press_text("Close its tabs")
    probe.wait_layout(prefs, "saved-closed-panel-removal", lambda panels:
                      bool(panels) and all(panel["name"] != "Discard" for panel in panels))
    probe.text_at("New Tab", ROWS)
    screenshot = probe.seat.screenshot("panel-close-needs-no-second-confirmation")
    require(not text_positions(screenshot, "Close 2 tabs", ROWS), "panel close asked twice")
    probe.navigate("Cedar")
    loads = probe.server.count("Cedar")
    probe.context(probe.row("Cedar"))
    probe.submenu("Move to")
    probe.choose("New panel", depth=1)
    probe.edit_name("New panel", "Transfer")
    probe.submit_editor()
    probe.rows("Cedar")
    probe.page("Cedar document")
    screenshot = probe.seat.screenshot("move-without-extra-blank")
    require(not text_positions(screenshot, "New Tab", ROWS), "move-to-new added a blank tab")
    probe.open_panel_menu(panel_nav_slot(4, 7), "Remove panel")
    probe.press_text("Move to Tabs")
    probe.rows("Cedar")
    probe.page("Cedar document")
    probe.wait_layout(prefs, "saved-moved-panel-removal", lambda panels:
                      bool(panels) and all(panel["name"] != "Transfer" for panel in panels))
    require(probe.server.count("Cedar") == loads, "panel transfer reloaded the tab")


def check_nav_controls(probe):
    picker, search, collapse, expand, remute = (panel_nav_slot(index, 6) for index in range(1, 6))
    probe.seat.click(*picker)
    probe.text_at("Reddit", ROWS)
    probe.seat.key("Escape")
    probe.navigate("Atlas")
    _, atlas_y = probe.row("Atlas")
    probe.modified_click_at((SIDEBAR_WIDTH // 2, atlas_y + TAB_PITCH), "ctrl")
    probe.navigate("Birch")
    probe.navigate("Cedar", new=True)
    probe.seat.click(*collapse)
    probe.rows("Atlas", "Cedar")
    probe.seat.click(*expand)
    probe.rows("Atlas", "Birch", "Cedar")
    count = (seat_px(22), SIDEBAR_TOP, seat_px(11), seat_px(15))
    probe.text_at("3", count, psm=10)
    probe.seat.click(*search)
    probe.seat.type("Birch")
    probe.rows("Atlas", "Birch")
    probe.text_at("1", count, psm=10)
    probe.seat.click(*search)
    probe.rows("Atlas", "Birch", "Cedar")
    probe.text_at("3", count, psm=10)
    probe.navigate_url(f"http://127.0.0.1:{probe.server.server_port}/audio.html")
    probe.page("Audio ready")
    # The engine logs the event before the browser view consumes it. Wait for
    # the panel audio badge to paint before clicking the global mute button.
    badge_size = STYLE["AUDIO_ICON_SIZE"]
    badge = (0, SIDEBAR_TOP + NAV_HEIGHT - badge_size - STYLE["MARGIN"],
             badge_size, badge_size)
    quiet = pixels(probe.seat.screenshot("quiet-panel"), badge)
    offset = len(probe.engine_log())
    probe.press_text("Start tone", DOCUMENT_CROP)
    probe.audio(offset, (True, False))
    probe.wait("panel-audio-badge", lambda image: pixels(image, badge) != quiet or None)
    offset = len(probe.engine_log())
    probe.seat.click(*remute)
    probe.audio(offset, (True, True))
    offset = len(probe.engine_log())
    probe.seat.click(*remute)
    probe.audio(offset, (True, False))
    probe.seat.click(*probe.text_at("Audio Probe", ROWS), button="middle")
    probe.rows("Atlas", "Birch")
    probe.seat.click(*BOTTOM_RECENT)
    left, top, right, bottom = RECENT_ROWS
    _, header_y = probe.text_at("Recently closed", (left, top, right - left, bottom - top))
    probe.seat.click(SIDEBAR_WIDTH // 2, header_y + seat_px(27))
    probe.page("Audio ready")
    check_framed_media(probe, badge, remute)


def check_framed_media(probe, badge, remute):
    url = f"http://127.0.0.1:{probe.server.server_port}/appearance-media-frame.html"
    probe.navigate_url(url)
    probe.page("Media ready")
    quiet = pixels(probe.seat.screenshot("quiet-media-frame"), badge)
    probe.press_text("Start tone", DOCUMENT_CROP)
    probe.page("Media playing")
    probe.wait("framed-panel-audio-badge", lambda image: pixels(image, badge) != quiet or None)
    x, y, width, height = badge
    position = (x + width // 2, y + height // 2)
    probe.seat.click(*position, button="middle")
    probe.page("Media paused")
    probe.seat.click(*position)
    probe.page("Media playing")
    probe.seat.click(*remute, button="middle")
    probe.page("Media paused")
    probe.seat.click(*remute, button="middle")
    probe.page("Media playing")


def check_site_route_and_group(probe, profile):
    probe.navigate("Atlas")
    probe.context(probe.row("Atlas"), "Site settings")
    probe.choose("Site settings")
    _, pattern_y = probe.text_at("Move URL pattern")
    probe.seat.click(SIDEBAR_WIDTH // 2, pattern_y + seat_px(24))
    probe.seat.type("/document/Atlas")
    selector = probe.text_at("No move rule")
    probe.seat.click(*selector)
    target = (0, selector[1] - seat_px(14), SIDEBAR_WIDTH, seat_px(29))
    probe.text_at("Tabs", target, psm=7)
    probe.seat.click(*selector)
    probe.text_at("Reddit", target, psm=7)
    probe.press_text("Save panel rule")
    probe.press_text("Cancel")
    probe.seat.click(*panel_nav_slot(0, 6))
    probe.navigate("Cedar", new=True)
    probe.row("Cedar")
    probe.seat.click(*probe.nav_color(REDDIT_COLOR))
    probe.create_group_for("Atlas", "Reference Group")
    probe.navigate("Birch", new=True)
    probe.navigate_url("= Reference Group")
    probe.seat.run("niri", "msg", "action", "close-window")
    probe.wait("clean-browser-exit", lambda _: True if "app exit status 0" in probe.engine_log() else None)

    saved = json.loads((profile / "data/browser/session.json").read_text())["windows"][0]
    group = next(tab for tab in saved["tabs"] if tab["url"] == "about:group")
    atlas = next(tab for tab in saved["tabs"] if tab["url"] == probe.server.url("Atlas"))
    birch = next(tab for tab in saved["tabs"] if tab["url"] == probe.server.url("Birch"))
    cedar = next(tab for tab in saved["tabs"] if tab["url"] == probe.server.url("Cedar"))
    require(cedar["panel"] == "tabs", saved)
    require(group["panel"] == "reddit" and atlas["parent"] == group["id"], saved)
    require(birch["parent"] == group["id"] and saved["active_panel"] == "reddit", saved)


def check_remote_group_move(probe, profile):
    from windows_check import expected_title, expect_windows, focus

    probe.navigate("Atlas")
    source = expect_windows(probe.seat, "Atlas")[expected_title("Atlas")]
    probe.seat.click(*probe.text_at("Poke document", DOCUMENT_CROP))
    probe.page("Document clicked")
    original_loads = probe.server.count("Atlas")
    probe.seat.key("n", CTRL)
    expect_windows(probe.seat, "Atlas", "New Tab")
    probe.navigate("Birch")
    target = expect_windows(probe.seat, "Atlas", "Birch")[expected_title("Birch")]
    probe.create_group_for("Birch", "Nightly Notes")
    focus(probe.seat, source)
    probe.navigate_url("= Nightly Notes")
    focus(probe.seat, target)
    probe.page("Document clicked")
    require(probe.server.count("Atlas") == original_loads, "remote group move reloaded the live page")
    probe.seat.run("niri", "msg", "action", "close-window")
    probe.wait("clean-browser-exit", lambda _: True if "app exit status 0" in probe.engine_log() else None)
    saved = json.loads((profile / "data/browser/session.json").read_text())["windows"][0]
    group = next(tab for tab in saved["tabs"] if tab["url"] == "about:group")
    atlas = next(tab for tab in saved["tabs"] if tab["url"] == probe.server.url("Atlas"))
    require(atlas["parent"] == group["id"], saved)


def check_copy_to_normal_window(probe):
    from windows_check import browser_windows, expect_exit, expected_title, expect_windows, focus, wait_for

    probe.navigate("Atlas")
    source = expect_windows(probe.seat, "Atlas")[expected_title("Atlas")]
    probe.seat.click(*probe.text_at("Poke document", DOCUMENT_CROP))
    probe.page("Document clicked")
    probe.seat.key("n", CTRL)
    expect_windows(probe.seat, "Atlas", "New Tab")
    probe.navigate("Birch")
    target = expect_windows(probe.seat, "Atlas", "Birch")[expected_title("Birch")]
    probe.seat.key("p", ("ctrl", "shift"))
    wait_for("private destination fixture did not open", lambda: len(browser_windows(probe.seat)) == 3 or None)
    probe.navigate("Cedar")
    focus(probe.seat, source)
    probe.context(probe.row("Atlas"), "Open copy in window")
    probe.choose("Open copy in window")
    probe.text_at("Open copy in window", WINDOW_PICKER_REGION)
    picker = probe.seat.screenshot("copy-picker-normal-window-only")
    require(not text_positions(picker, "Cedar", WINDOW_PICKER_REGION), "private window shown as a copy destination")
    probe.press_text("Seat Tabs: Birch", WINDOW_PICKER_REGION)
    focus(probe.seat, target)
    probe.page("Atlas document")
    probe.rows("Birch", "Atlas")
    focus(probe.seat, source)
    probe.page("Document clicked")
    probe.seat.key("q", ("ctrl", "shift"))
    expect_exit(probe)


def check_drag_nav_separators(probe, prefs):
    y = SIDEBAR_TOP + NAV_HEIGHT // 2
    delimiter_x = STYLE["GRID_INSET"] + STYLE["NAV_BUTTON"] + STYLE["GRID_GAP"] + STYLE["NAV_CONTROL_SPACER"] // 2
    first_x = STYLE["GRID_INSET"] + STYLE["NAV_BUTTON"] // 2
    probe.seat.drag((delimiter_x, y), (first_x, y))

    def order(*tokens):
        actual = tomllib.loads(prefs.read_text())["sidebar.nav_layout"].split()
        return actual if actual[:len(tokens)] == list(tokens) else None

    probe.wait("dragged-delimiter-before-first-panel", lambda _: order("sd-0", "panel-0", "panel-1"))
    first_x += STYLE["NAV_CONTROL_SPACER"] + STYLE["GRID_GAP"]
    spacer_x = SIDEBAR_WIDTH // 2 + STYLE["NAV_BUTTON"] // 2
    probe.seat.drag((spacer_x, y), (first_x, y))
    probe.wait("dragged-spacer-before-first-panel", lambda _: order("sd-0", "sp-0", "panel-0", "panel-1"))
    probe.seat.move(*PARK)
    x, _ = probe.nav_color(REDDIT_COLOR)
    require(x > SIDEBAR_WIDTH // 3, "the moved spacer did not shift the panel right")


def separator_preferences():
    return PREFS + '''"sidebar.nav_inline" = false
"sidebar.nav_layout" = "panel-0 sd-0 panel-1 sp-0 settings panels"
[panel_layout]
next_id = 2
[[panel_layout.panels]]
id = 0
name = "First Panel"
color = "purple"
[[panel_layout.panels]]
id = 1
name = "Second Panel"
color = "green"
'''


def check_row_drop_container(probe, profile):
    probe.navigate("Birch")
    probe.navigate("Atlas", new=True)
    source_y = probe.row("Atlas")[1]
    offset = len(probe.engine_log())
    probe.seat.move(140, source_y)
    probe.seat._pointer("down left")
    try:
        probe.seat.move(190, source_y)
        time.sleep(0.4)
        probe.seat.move(*PARK)
        # The pinned drop placeholder shifts rows after a drag starts.
        parent_y = probe.row("Birch")[1]
        probe.seat.move(140, parent_y)
        time.sleep(0.25)
    finally:
        probe.seat._pointer("up left")
    probe.wait("row-drop-used-container", lambda _:
               'container: Some("work")' in probe.engine_log()[offset:] or None)
    probe.page("Atlas document")
    probe.seat.run("niri", "msg", "action", "close-window")
    probe.wait("clean-browser-exit", lambda _: True if "app exit status 0" in probe.engine_log() else None)
    saved = json.loads((profile / "data/browser/session.json").read_text())["windows"][0]
    atlas = next(tab for tab in saved["tabs"] if tab["url"] == probe.server.url("Atlas"))
    birch = next(tab for tab in saved["tabs"] if tab["url"] == probe.server.url("Birch"))
    require(atlas["parent"] == birch["id"] and atlas["container"] == "work", saved)
    require(birch["container"] is None, "the untouched parent changed container")


def check_shortcut_rows(probe):
    probe.navigate("Cedar")
    _, tab_y = probe.row("Cedar")
    button = STYLE["NEW_TAB_BUTTON"]
    margin = STYLE["MARGIN"]
    wide_y = tab_y + TAB_PITCH // 2 + button + 2 * margin + button // 2
    probe.seat.click(SIDEBAR_WIDTH // 2, wide_y)
    probe.page("Atlas document")
    probe.rows("Cedar", "Atlas")
    probe.select_chip(ORANGE, ROWS)


def shortcut_preferences(server):
    return PREFS + f'''[panel_layout]
next_id = 1
[[panel_layout.panels]]
id = 0
name = "Tabs"
[[panel_layout.panels.new_tab_buttons]]
url = "{server.url('Birch')}"
[[panel_layout.panels.new_tab_buttons]]
[[panel_layout.panels.new_tab_buttons]]
url = "{server.url('Atlas')}"
container = "work"
'''


def check_temporary_history_panel(probe):
    probe.navigate("Atlas")
    probe.seat.click(*panel_nav_slot(1, 4))
    header = (0, TAB_LIST_TOP, SIDEBAR_WIDTH // 2, TAB_PITCH)
    visit = (0, TAB_LIST_TOP + TAB_PITCH, SIDEBAR_WIDTH * 2 // 3, TAB_PITCH)
    probe.text_at("Today", header, psm=7)
    probe.text_at("Atlas", visit, psm=7)
    probe.seat.move(*PARK)

    def back_at_tabs(image):
        first_row = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_PITCH)
        return text_positions(image, "Atlas", first_row) or None

    probe.wait("temporary-history-returns-to-tabs", back_at_tabs)


TEMPORARY_PANEL_PREFS = PREFS + '''[panel_layout]
next_id = 2
[[panel_layout.panels]]
id = 0
name = "Tabs"
[[panel_layout.auxiliary]]
id = 1
kind = "history"
name = "Quick History"
icon = "clock"
color = "toolbar"
temporary = true
'''


def check_vertical_overflow(probe, profile):
    # The picker is pinned first. The last panel falls below the rail and is
    # reachable only through the picker at this viewport height.
    rail_button = STYLE["NAV_BUTTON"] // 2 + STYLE["MARGIN"]
    probe.seat.click(rail_button, SIDEBAR_TOP + rail_button)
    probe.press_text("Overflow Target", (STYLE["NAV_HEIGHT"], 0, SIDEBAR_WIDTH, SCREEN_HEIGHT))
    probe.navigate("Atlas")
    rail_width = STYLE["NAV_HEIGHT"]
    probe.text_at("Atlas", (rail_width, SIDEBAR_TOP, SIDEBAR_WIDTH - rail_width, TAB_PITCH))
    probe.seat.run("niri", "msg", "action", "close-window")
    probe.wait("clean-browser-exit", lambda _: True if "app exit status 0" in probe.engine_log() else None)
    session = json.loads((profile / "data/browser/session.json").read_text())["windows"][0]
    atlas = next(tab for tab in session["tabs"] if tab["url"] == probe.server.url("Atlas"))
    require(atlas["panel"] == session["active_panel"] == "panel-21", session)


def vertical_preferences():
    preferences = PREFS + '"sidebar.nav_mode" = "vertical"\n"sidebar.nav_layout" = "hdn panels add_tp settings"\n'
    preferences += '[panel_layout]\nnext_id = 22\n'
    for index in range(22):
        name = "Overflow Target" if index == 21 else f"Sample {index}"
        preferences += f'[[panel_layout.panels]]\nid = {index}\nname = "{name}"\n'
    return preferences


def prepare_profile(profile, preferences=PREFS):
    config = profile / "config"
    config.joinpath("browser").mkdir(parents=True)
    write_text_scale(config)
    config.joinpath("browser/containers.toml").write_text(CONTAINER_PROFILE)
    prefs = config / "browser/prefs.toml"
    prefs.write_text(preferences)
    return prefs


def run_seat(binary, server, out, profile, check):
    env = {f"XDG_{kind}_HOME": str(profile / kind.lower()) for kind in ("CONFIG", "DATA", "CACHE")}
    env["RUST_LOG"] = "browser=debug,warn"
    with Seat([str(binary)], out, env=env, scale=1.0) as private:
        private.wait_for_window("browser")
        probe = Panels(private, server)
        try:
            return check(probe)
        finally:
            out.joinpath("observations.json").write_text(json.dumps(probe.observations, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    out = args.out.resolve()
    binary = Path(os.environ["CARGO_TARGET_DIR"]) / "debug/browser"
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        profile = out / "saved"
        prefs = prepare_profile(profile)
        panel_id = run_seat(binary, server, out / "edit", profile, lambda probe: configure_and_reorder(probe, prefs))
        run_seat(binary, server, out / "restart", profile, lambda probe: check_restart(probe, prefs, panel_id))
        profile = out / "transfers"
        prefs = prepare_profile(profile, PREFS + '\n"tabs.warn_on_multi_close" = "any"\n')
        run_seat(binary, server, out / "remove", profile, lambda probe: create_and_remove(probe, prefs))
        profile = out / "navigation"
        prepare_profile(profile, NAV_PREFS)
        run_seat(binary, server, out / "nav", profile, check_nav_controls)
        routed = out / "routing"
        routing_layout = '"menu.tab_layout" = \'["site_settings","group"]\'\n'
        prepare_profile(routed, PREFS + routing_layout)
        run_seat(binary, server, out / "routing-seat", routed, lambda probe: check_site_route_and_group(probe, routed))
        vertical = out / "vertical"
        prepare_profile(vertical, vertical_preferences())
        run_seat(binary, server, out / "vertical-seat", vertical,
                 lambda probe: check_vertical_overflow(probe, vertical))
        window_preferences = PREFS + '"windows.mark_window" = true\n"windows.title_prefix" = "Seat %PN: "\n'
        remote = out / "remote-group"
        group_layout = '"menu.tab_layout" = \'["group"]\'\n'
        prepare_profile(remote, window_preferences + group_layout)
        run_seat(binary, server, out / "remote-group-seat", remote,
                 lambda probe: check_remote_group_move(probe, remote))
        copy = out / "window-copy"
        copy_layout = '"menu.tab_layout" = \'["copy_in_window","close"]\'\n'
        prepare_profile(copy, window_preferences + copy_layout)
        run_seat(binary, server, out / "window-copy-seat", copy, check_copy_to_normal_window)
        row = out / "row-drop"
        prepare_profile(row, PREFS + '[panel_layout]\nnext_id = 1\n[[panel_layout.panels]]\nid = 0\nname = "Tabs"\ndrop_container = "work"\n')
        run_seat(binary, server, out / "row-drop-seat", row, lambda probe: check_row_drop_container(probe, row))
        separators = out / "nav-separators"
        prefs = prepare_profile(separators, separator_preferences())
        run_seat(binary, server, out / "nav-separators-seat", separators,
                 lambda probe: check_drag_nav_separators(probe, prefs))
        shortcuts = out / "new-tab-shortcuts"
        prepare_profile(shortcuts, shortcut_preferences(server))
        run_seat(binary, server, out / "new-tab-shortcuts-seat", shortcuts, check_shortcut_rows)
        temporary = out / "temporary-history"
        prepare_profile(temporary, TEMPORARY_PANEL_PREFS)
        run_seat(binary, server, out / "temporary-history-seat", temporary, check_temporary_history_panel)
        server.shutdown()
    results = ["create/configure/rename/reorder", "restart", "new-panel menu/move-to-new/remove",
               "hidden picker/search/collapse/expand/remute/recently closed", "site route and address group move",
               "vertical picker overflow", "live address move to a group in another window",
               "copy picker excludes private destinations and keeps the source", "row drop uses target container",
               "drag navigation spacers and delimiters", "open a container shortcut after a new-tab separator",
               "temporary History returns to tabs after pointer leave"]
    out.joinpath("results.json").write_text(json.dumps({"passed": results}, indent=2) + "\n")
    print(f"PASS: {', '.join(results)}. Evidence: {out}")


if __name__ == "__main__":
    main()
