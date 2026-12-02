"""Exercise outside tear-off, bookmark hover, and Wayland window drag routing."""

import argparse
import os
from pathlib import Path
import re
from concurrent.futures import ThreadPoolExecutor
from threading import Thread
import time
from unittest.mock import patch

import seat
from layout import BOOKMARK_ROWS, SCREEN_WIDTH, SIDEBAR_WIDTH, TAB_LIST_TOP, TAB_PITCH, panel_nav_slot
from private_windows_check import window_id
from search_check import keyed_bookmarks_profile
from sidebar_check import require
from tab_menu_check import CTRL, DocumentServer
from windows_check import browser_windows, dimensions, expect_exit, find_text, focus, run_seat, wait_for

HALF = SCREEN_WIDTH // 2
RELEASE = re.compile(r"wl_pointer#\d+\.button\(\d+, \d+, 272, 0\)")
ENTER = re.compile(r"wl_pointer#\d+\.enter\(\d+, wl_surface#\d+, ([\d.]+), ([\d.]+)\)")


def sidebar_text(probe, label, offset=0):
    x, y, w, h = dimensions(BOOKMARK_ROWS)
    region = (x + offset, y, w, h)
    return probe.wait(f"{label.replace(' ', '-')}-{offset}", lambda image: find_text(image, label, region))


def side_by_side(probe):
    probe.navigate("Atlas")
    first = window_id(probe, "Atlas")
    probe.seat.key("n", CTRL)
    second = window_id(probe, "New Tab")
    probe.navigate("Birch")
    for identifier in (first, second):
        probe.seat.run("niri", "msg", "action", "set-window-width", "--id", str(identifier), "50%")
        wait_for(f"window {identifier} did not fit half the output", lambda: next((w for w in browser_windows(probe.seat)
            if w["id"] == identifier and w["layout"]["window_size"][0] == HALF), None))
    focus(probe.seat, first)
    sidebar_text(probe, "Atlas")
    sidebar_text(probe, "Birch", HALF)
    return first, second


def begin_drag(probe, source):
    x, y = source
    probe.seat.move(x, y)
    probe.seat._pointer("down left")
    probe.seat.move(x + 16, y)


def drag(probe, source, destination):
    begin_drag(probe, source)
    sx, sy = source
    dx, dy = destination
    time.sleep(.4)
    for step in range(1, 11):
        probe.seat.move(sx + (dx - sx) * step // 10, sy + (dy - sy) * step // 10)
        time.sleep(.02)
    probe.seat._pointer("up left")


def check_outside(probe):
    first, source = side_by_side(probe)
    require(first != source, "fixture did not open separate browser windows")
    focus(probe.seat, source)
    # Move from the right window to its left, beyond x=0 in source-local coordinates.
    drag(probe, sidebar_text(probe, "Birch", HALF), (SIDEBAR_WIDTH + 85, 320))
    wait_for("a release left of the source viewport did not tear off", lambda: next((
        w for w in browser_windows(probe.seat) if w["id"] not in (source, first)
        and "Birch" in (w["title"] or "")), None))
    require(probe.server.count("Birch") == 1, "tear-off reloaded the original tab")
    require(window_id(probe, "Atlas") == first, "the unrelated window changed")


def check_copy_outside(probe):
    probe.navigate("Atlas")
    source = window_id(probe, "Atlas")
    start = sidebar_text(probe, "Atlas")
    begin_drag(probe, start)
    probe.seat.move(SIDEBAR_WIDTH + 85, 320)
    time.sleep(.4)
    with ThreadPoolExecutor(max_workers=1) as pool:
        ctrl = pool.submit(probe.seat.run, "wtype", "-M", "ctrl", "-s", "750", "-m", "ctrl")
        time.sleep(.25)
        probe.seat._pointer("up left")
        ctrl.result()
    windows = wait_for("Ctrl-release did not make a second Atlas window", lambda: [
        window for window in browser_windows(probe.seat) if "Atlas" in (window["title"] or "")
    ] if len(browser_windows(probe.seat)) == 2 else None)
    require(len(windows) == 2 and source in {window["id"] for window in windows},
            "Ctrl-release did not keep the original loaded tab")
    probe.page("Atlas document")


def check_platform_handoff(probe):
    source, destination = side_by_side(probe)
    start = sidebar_text(probe, "Atlas")
    x, y = sidebar_text(probe, "Birch", HALF)
    offset = len(probe.engine_log())
    drag(probe, start, (x, y))

    def release_tail():
        trace = probe.engine_log()[offset:]
        release = RELEASE.search(trace)
        return trace[release.end():] if release else None

    wait_for("no delivered Wayland button release", release_tail)
    # Data mode prevents tear-off from changing the compositor focus.
    time.sleep(.2)
    require(not ENTER.search(release_tail()), "Wayland entered the destination on a stationary release")
    require(window_id(probe, "Atlas") == source and window_id(probe, "Birch") == destination,
            "data mode changed the windows")
    probe.seat.move(x + 4, y)
    enter = wait_for("no destination enter after moving again", lambda: ENTER.search(release_tail()))
    require(abs(float(enter[1]) - (x + 4 - HALF)) < 2, "pointer did not enter the sibling sidebar")


def check_hover(probe):
    probe.navigate("Atlas")
    begin_drag(probe, sidebar_text(probe, "Atlas"))
    # One tab panel, two named bookmark panels, then the linked-folder launcher.
    probe.seat.move(*panel_nav_slot(3, 4))
    sidebar_text(probe, "Arctic Orchid")
    probe.seat._pointer("up left")
    probe.seat.click(*panel_nav_slot(0, 4))
    # After the drop, Bookmarks also contains Atlas until Tabs repaints.
    first_tab = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_PITCH)
    source = probe.wait("tabs-ready-before-named-hover", lambda image: find_text(image, "Atlas", first_tab))
    begin_drag(probe, source)
    probe.seat.move(*panel_nav_slot(2, 4))
    sidebar_text(probe, "Pacific Orchid")
    probe.seat._pointer("up left")
    require(probe.server.count("Atlas") == 1, "opening the linked subpanel reloaded the dragged tab")


CASES = {
    "outside-win": check_outside,
    "outside-copy": check_copy_outside,
    "handoff-probe": check_platform_handoff,
    "linked-hover": check_hover,
}


def run_case(binary, profile, case, server):
    config = profile / "config/browser"
    if case == "linked-hover":
        keyed_bookmarks_profile(profile, server.url("Atlas"))
        prefs = config / "prefs.toml"
        nav = ('"sidebar.nav_layout" = "panels bookmarks"\n'
               '"sidebar.subpanel_history" = false\n'
               '"sidebar.subpanel_recently_closed" = false\n')
        prefs.write_text(nav + prefs.read_text())
    else:
        config.mkdir(parents=True)
        mode = "data" if case == "handoff-probe" else "win"
        (config / "prefs.toml").write_text(f'"tabs.dnd_outside" = "{mode}"\n')

    def checks(probe):
        CASES[case](probe)
        probe.seat.key("q", ("ctrl", "shift"))
        expect_exit(probe)

    env = {"WAYLAND_DEBUG": "client"} if case == "handoff-probe" else {}
    with patch.dict(os.environ, env):
        run_seat(binary, profile, server, profile, checks)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("cases", choices=tuple(CASES), nargs="*", help="default: run all cases")
    args = parser.parse_args()
    output = args.output.resolve()
    selected = set(args.cases)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve() / "debug"
    seat.VPOINTER = target / "examples/vpointer"
    for case in CASES:
        if selected and case not in selected:
            continue
        with DocumentServer() as server:
            Thread(target=server.serve_forever, daemon=True).start()
            try:
                run_case(target / "browser", output / case, case, server)
            finally:
                server.shutdown()
        print(f"PASS: {case}", flush=True)


if __name__ == "__main__":
    main()
