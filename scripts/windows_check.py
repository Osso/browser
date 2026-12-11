"""Window lifecycle, live tab moves and restore on the private cage+niri seat.

Run from scripts/: python windows_check.py OUT
Build first: cargo build --bin browser --example vpointer. Set CARGO_TARGET_DIR only for a custom build directory.
"""

import argparse
import json
import time
from pathlib import Path
from threading import Thread

import seat
from config_check import filter_rows, filtered
from layout import (BOOKMARK_ROWS, BOOKMARKS_WITH_TOP_HISTORY, CONFIG_ROW_ACTION, DOCUMENT_CROP, HISTORY_ROWS,
                    MENU_WIDTH, PAGE_MIDDLE, TOP_HISTORY_BUTTON, TOP_HISTORY_PREF, WINDOW_PICKER_REGION,
                    WINDOW_PREVIEW_HEIGHT, panel_nav_slot, seat_px)
from panels_check import MAIN_COLOR, PREFS as PANEL_PREFS, prepare_profile, run_seat as run_panel_seat
from sidebar_check import pixels, require, words
from tab_menu_check import CONTAINER_PROFILE, CTRL, DocumentServer, Probe, menu_crop, text_positions
from session_store import read_session

PREFS = '''"panels.tabs.default_container" = "work"
"windows.mark_window" = true
"windows.title_prefix" = "Seat %PN: "
"windows.picker_previews" = true
"tabs.askNewBookmarkPlace" = false
'''


def wait_for(name, check, timeout=8):
    deadline = time.monotonic() + timeout
    while True:
        value = check()
        if value is not None:
            return value
        require(time.monotonic() < deadline, name)
        time.sleep(.15)


def expected_title(page, panel="Tabs"):
    return f"Seat {panel}: {page} — {panel} — Browser"


def browser_windows(private):
    raw = json.loads(private.run("niri", "msg", "--json", "windows"))
    return [window for window in raw if window["app_id"] == "browser"]


def expect_windows(private, *pages):
    return expect_titles(private, [expected_title(page) for page in pages])


def expect_titles(private, expected):
    titles = sorted(expected)

    def matching_windows():
        windows = browser_windows(private)
        observed = sorted(window["title"] or "" for window in windows)
        if observed == titles:
            return {window["title"]: window["id"] for window in windows}
        return None

    return wait_for(f"Expected window titles {titles!r}", matching_windows)


def focus(private, identifier):
    # Repeat the request: niri can ignore it while a new window is still mapping.
    def focused():
        private.run("niri", "msg", "action", "focus-window", "--id", str(identifier))
        active = json.loads(private.run("niri", "msg", "--json", "focused-window"))
        return active if active and active["id"] == identifier else None

    wait_for(f"window {identifier} did not take focus", focused)


def close(private, identifier):
    private.run("niri", "msg", "action", "close-window", "--id", str(identifier))


def expect_exit(probe):
    probe.seat.wait_for_app_exit()
    require("panicked" not in probe.engine_log(), "browser panicked during the seat run")


def find_text(image, label, region):
    return next(iter(text_positions(image, label, region)), None)


def window_menu_entry(probe):
    x = probe.anchor[0] + MENU_WIDTH

    def position(image):
        crop = menu_crop(image, x)
        if crop is None:
            return None
        labels = words(image, crop, factor=3, psm=6)
        matching = [(left, top) for word, left, top in labels if word.lower().startswith("window")]
        # The first row also contains “window”, after “New”.
        return max(matching, key=lambda point: point[1], default=None) if len(matching) == 2 else None

    return probe.wait("window-menu-entry", position)


def verify_preview(probe, title):
    def preview(image):
        if not find_text(image, "Move to window", WINDOW_PICKER_REGION):
            return None
        row = find_text(image, f"Seat Tabs: {title}", WINDOW_PICKER_REGION)
        if row is None:
            return None
        left, top = row
        center = WINDOW_PICKER_REGION[0] + WINDOW_PICKER_REGION[2] // 2
        sample = (center - 40, top - WINDOW_PREVIEW_HEIGHT + 25, 80, 30)
        white = sum(min(pixel[:3]) > 220 for pixel in pixels(image, sample))
        return (left, top) if white >= 1000 else None

    return probe.wait(f"picker-preview-{title}", preview)


def open_destination_picker(probe, tab, destination):
    probe.context(probe.row(tab))
    probe.submenu("Move to")
    probe.seat.click(*window_menu_entry(probe))
    return verify_preview(probe, destination)


def move_to_existing(probe):
    open_destination_picker(probe, "Atlas", "Birch")
    probe.seat.key("Escape")
    probe.wait("picker-dismissed", lambda image: True if not find_text(image, "Move to window", WINDOW_PICKER_REGION) else None)
    open_destination_picker(probe, "Atlas", "Birch")
    probe.seat.key("Down")
    probe.seat.key("Return")


def check_shared_profile(probe):
    probe.session("present")
    probe.seat.click(*BOOKMARKS_WITH_TOP_HISTORY)
    probe.wait("shared-bookmarks", lambda image: find_text(image, "Atlas", dimensions(BOOKMARK_ROWS)))
    wait_for("bookmarks panel title did not update", lambda: next((w for w in browser_windows(probe.seat)
                if w["title"] == expected_title("Birch", "Bookmarks")), None))
    probe.seat.click(*BOOKMARKS_WITH_TOP_HISTORY)
    probe.seat.click(*TOP_HISTORY_BUTTON)
    probe.seat.move(*PAGE_MIDDLE)
    probe.wait("shared-history", lambda image: find_text(image, "Atlas", dimensions(HISTORY_ROWS)))
    probe.seat.click(*TOP_HISTORY_BUTTON)


def dimensions(bounds):
    left, top, right, bottom = bounds
    return left, top, right - left, bottom - top


def check_shared_title_preference(probe):
    private = probe.seat
    private.key("n", CTRL)
    expect_windows(private, "Cedar", "Atlas", "New Tab")
    probe.navigate_url("about:config")
    config = expect_windows(private, "Cedar", "Atlas", "about:config")[expected_title("about:config")]
    key = "windows.update_sidebar_title"
    filter_rows(private, key)
    probe.wait("title-pref-before-toggle", lambda image: True if filtered(image, key, "true")[0] else None)
    private.click(*CONFIG_ROW_ACTION)
    expect_titles(private, [f"Seat Tabs: {page} — Browser" for page in ("Cedar", "Atlas", "about:config")])
    private.click(*CONFIG_ROW_ACTION)
    expect_windows(private, "Cedar", "Atlas", "about:config")
    close(private, config)
    expect_windows(private, "Cedar", "Atlas")


def check_moves(probe):
    private = probe.seat
    probe.navigate("Atlas")
    private.key("d", CTRL)
    probe.navigate("Cedar", new=True)
    probe.activate("Atlas")
    original = expect_windows(private, "Atlas")[expected_title("Atlas")]
    private.key("n", CTRL)
    expect_windows(private, "Atlas", "New Tab")
    probe.navigate("Birch")
    destination = expect_windows(private, "Atlas", "Birch")[expected_title("Birch")]
    probe.rows("Birch")
    check_shared_profile(probe)
    focus(private, original)
    probe.rows("Atlas", "Cedar")
    point = probe.wait("document-button", lambda image: find_text(image, "Poke document", DOCUMENT_CROP))
    private.click(*point)
    probe.page("Document clicked")
    move_to_existing(probe)
    expect_windows(private, "Cedar", "Atlas")
    probe.rows("Cedar")
    focus(private, destination)
    probe.page("Document clicked")
    private.screenshot("live-document-existing-window")
    probe.rows("Birch", "Atlas")
    require(probe.server.count("Atlas") == 1, "moving to an existing window reloaded Atlas")
    probe.context(probe.row("Atlas"))
    probe.submenu("Move to")
    probe.seat.click(*probe.menu_item("New window", depth=1))
    new_window = expect_windows(private, "Cedar", "Birch", "Atlas")[expected_title("Atlas")]
    focus(private, new_window)
    probe.page("Document clicked")
    private.screenshot("live-document-new-window")
    probe.rows("Atlas")
    require(probe.server.count("Atlas") == 1, "moving to a new window reloaded Atlas")
    require(probe.engine_log().count("moved live tab") == 2, "expected two live engine transfers")
    close(private, destination)
    expect_windows(private, "Cedar", "Atlas")
    focus(private, original)
    probe.navigate("Delta", new=True)
    probe.activate("Cedar")
    check_shared_title_preference(probe)
    focus(private, original)
    private.key("q", ("ctrl", "shift"))
    expect_exit(probe)


def check_restored(probe):
    private = probe.seat
    ids = expect_windows(private, "Cedar", "Atlas")
    cedar, atlas = (ids[expected_title(page)] for page in ("Cedar", "Atlas"))
    focus(private, atlas)
    probe.page("Atlas document")
    probe.rows("Atlas")
    focus(private, cedar)
    probe.page("Cedar document")
    probe.rows("Cedar", "Delta")
    restored_containers = [line for line in probe.engine_log().splitlines()
                           if 'ContainerChanged' in line and 'container: Some("work")' in line]
    require(len(restored_containers) == 2, "the restored windows lost their named container")
    move_unopened_tab(probe, cedar, atlas)
    close(private, atlas)
    expect_exit(probe)


def move_unopened_tab(probe, source, destination):
    private = probe.seat
    require(probe.server.count("Delta") == 1, "the inactive tab loaded during restore")
    private.click(*open_destination_picker(probe, "Delta", "Atlas"))
    probe.rows("Cedar")
    close(private, source)
    expect_windows(private, "Atlas")
    focus(private, destination)
    probe.rows("Atlas", "Delta")
    require(probe.server.count("Delta") == 1, "the inactive tab loaded during transfer")
    probe.activate("Delta")
    require(probe.server.count("Delta") == 2, "activating the moved tab did not load it once")
    require("moved live tab" not in probe.engine_log(), "unopened rows must not need a live view")


def check_shared_panel_removal(probe):
    private = probe.seat
    birch_loads = probe.server.count("Birch")
    tabs = probe.nav_color(MAIN_COLOR, seat_px(31))
    probe.open_panel_menu(tabs, "New panel")
    probe.edit_name("New panel", "Research")
    probe.submit_editor()
    probe.navigate("Atlas")
    atlas = expect_titles(private, [expected_title("Atlas", "Research")])
    original = atlas[expected_title("Atlas", "Research")]
    private.key("n", CTRL)
    expect_titles(private, [expected_title("Atlas", "Research"), expected_title("New Tab")])
    research = panel_nav_slot(4, 7)
    private.click(*research)
    probe.navigate("Birch")
    probe.row("Birch")
    titles = expect_titles(private, [expected_title("Atlas", "Research"), expected_title("Birch", "Research")])
    sibling = titles[expected_title("Birch", "Research")]
    focus(private, original)
    probe.open_panel_menu(research, "Remove panel")
    probe.press_text("Close its tabs")
    expect_windows(private, "New Tab", "Birch")
    focus(private, sibling)
    probe.page("Birch document")
    probe.row("Birch")
    require(probe.server.count("Birch") == birch_loads + 1, "removing a shared panel reloaded a sibling tab")
    private.key("q", ("ctrl", "shift"))
    expect_exit(probe)


def run_seat(binary, out, server, profile, checks):
    env = {f"XDG_{name.upper()}_HOME": str(profile / name) for name in ("data", "config", "cache")}
    with seat.Seat([str(binary)], out, scale=1, env={**env, "RUST_LOG": "browser=debug"}) as private:
        probe = Probe(private, server)
        try:
            private.wait_for_window("browser")
            checks(probe)
        finally:
            (out / "observations.json").write_text(json.dumps(probe.observations, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    out = parser.parse_args().out.resolve()
    target = seat.TARGET.resolve() / "debug"
    binary = target / "browser"
    require(binary.is_file() and seat.VPOINTER.is_file(), f"build browser and vpointer in {target}")
    first = out / "initial"
    config = first / "config/browser"
    config.mkdir(parents=True, exist_ok=True)
    (config / "prefs.toml").write_text(PREFS + TOP_HISTORY_PREF)
    (config / "containers.toml").write_text(CONTAINER_PROFILE)
    with DocumentServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            run_seat(binary, first, server, first, check_moves)
            run_seat(binary, out / "restored", server, first, check_restored)
            saved = read_session(first / "data/browser/session.json")["windows"]
            require(len(saved) == 1, "closing the last window did not leave one snapshot")
            last = saved[0]
            active = next(tab for tab in last["tabs"] if tab["id"] == last["active_tab"])
            require(active["title"] == "Delta", "last-window close did not save its active tab")
            panels = out / "shared-panels"
            prepare_profile(panels, PREFS + PANEL_PREFS)
            run_panel_seat(binary, server, panels, panels, check_shared_panel_removal)
        finally:
            server.shutdown()
    print("PASS: Ctrl+N, shared profile and panels, title picker, live moves, restore and last-window exit")


if __name__ == "__main__":
    main()
