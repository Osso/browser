"""Check shortcut icons and Recently Closed timestamp sizes in a private seat.

Build browser and vpointer in CARGO_TARGET_DIR, then run:
    python scripts/sidebar_icon_type_check.py OUT [--case icons|timestamps]
"""

import argparse
from collections import Counter
from functools import partial
import json
from pathlib import Path
from threading import Thread
import tomllib

from PIL import Image

from layout import MARGIN, PAGE_MIDDLE, RECENT_ROWS, SCREEN_HEIGHT, SIDEBAR_WIDTH, STYLE
from panels_check import ORANGE, PREFS, ROWS, prepare_profile, run_seat
from private_windows_check import window_id, wait_closed
from recent_check import open_recent
from seat import FIXTURES, TARGET
from sidebar_check import require
from tab_menu_check import CTRL, DocumentHandler, DocumentServer, text_positions
from windows_check import close, dimensions, expect_exit, focus

SITE_ICON = (255, 0, 224)  # sidebar-maple.png
BUTTON = STYLE["NEW_TAB_BUTTON"]
SHORTCUTS = ("site", "other host", "container only", "container and URL")


class TrackedHandler(DocumentHandler):
    def do_GET(self):
        with self.server.lock:
            self.server.requests[self.path] += 1
        super().do_GET()


class FixtureServer(DocumentServer):
    def __init__(self):
        super().__init__()
        self.requests = Counter()
        self.RequestHandlerClass = partial(TrackedHandler, directory=FIXTURES)

    def traffic(self):
        with self.lock:
            return dict(self.requests)


def shortcut_center(index):
    x = SIDEBAR_WIDTH - MARGIN - BUTTON // 2 - (len(SHORTCUTS) - 1 - index) * (BUTTON + MARGIN)
    return x, SCREEN_HEIGHT - MARGIN - BUTTON // 2


def shortcut_pixels(image, index):
    x, y = shortcut_center(index)
    radius = STYLE["FAVICON"] // 2
    with Image.open(image) as screen:
        crop = screen.crop((x - radius, y - radius, x + radius, y + radius)).convert("RGB")
        return crop.get_flattened_data()


def cold_shortcuts(probe):
    probe.seat.move(*PAGE_MIDDLE)
    image = probe.seat.screenshot("cold-shortcuts")
    glyphs = [shortcut_pixels(image, i) for i in range(len(SHORTCUTS))]
    for label, glyph in zip(SHORTCUTS, glyphs):
        require(len(set(glyph)) > 1 and SITE_ICON not in glyph, f"missing original glyph for {label}")
    require(all(ORANGE in glyph for glyph in glyphs[2:]), "container colors not visible")
    return glyphs


def check_glyphs(probe, name, baseline, *, warm=False):
    def observe(image):
        observed = [shortcut_pixels(image, i) for i in range(len(SHORTCUTS))]
        expected_site = observed[0].count(SITE_ICON) >= 64 if warm else observed[0] == baseline[0]
        return {"site_icon_pixels": observed[0].count(SITE_ICON), "other_glyphs_unchanged": True} if (
            expected_site and observed[1:] == baseline[1:]) else None
    probe.wait(name, observe)


def check_shortcut_icons(probe, prefs):
    seat = probe.seat
    original_prefs = tomllib.loads(prefs.read_text())["panel_layout"]
    baseline = cold_shortcuts(probe)
    require(probe.server.traffic() == {}, "cold shortcut render caused an HTTP request")
    probe.navigate("Atlas", new=True)
    normal = window_id(probe, "Atlas")
    check_glyphs(probe, "same-host-icon-from-a-different-path", baseline, warm=True)

    check_window_isolation(probe, normal, baseline)
    traffic = probe.server.traffic()
    seat.key("w", CTRL)
    require(window_id(probe, "New Tab") == normal, "did not close the source tab")
    check_glyphs(probe, "icon-survives-closing-source-tab", baseline, warm=True)
    require(probe.server.traffic() == traffic, "rendering warm shortcuts caused HTTP traffic")
    require(all(path not in traffic for path in ("/document/Birch", "/document/Cedar", "/document/Delta")),
            f"a shortcut navigated before activation: {traffic}")
    probe.observations["http-before-activation"] = traffic

    seat.click(*shortcut_center(0))
    probe.page("Birch document")
    seat.click(*shortcut_center(2))
    probe.select_chip(ORANGE, ROWS)
    offset = len(probe.engine_log())
    seat.click(*shortcut_center(3))
    probe.page("Delta document")
    probe.wait("url-and-container-action", lambda _: 'container: Some("work")' in probe.engine_log()[offset:] or None)
    probe.select_chip(ORANGE, (0, probe.row("Delta")[1] - 8, SIDEBAR_WIDTH, 16))
    close(seat, normal)
    expect_exit(probe)
    require(tomllib.loads(prefs.read_text())["panel_layout"] == original_prefs, "shortcut settings changed")
    return baseline


def check_window_isolation(probe, normal, baseline):
    seat = probe.seat
    traffic = probe.server.traffic()
    seat.key("n", CTRL)
    other = window_id(probe, "New Tab")
    focus(seat, other)
    check_glyphs(probe, "other-normal-window-miss", baseline)
    close(seat, other)
    wait_closed(probe, other)
    focus(seat, normal)
    seat.key("p", ("ctrl", "shift"))
    private = window_id(probe, "New Tab", private=True)
    focus(seat, private)
    check_glyphs(probe, "private-window-miss", baseline)
    require(probe.server.traffic() == traffic, "rendering shortcuts in another window caused HTTP traffic")

    probe.navigate_url(probe.server.url("Amber").replace("127.0.0.1", "localhost"))
    probe.page("Amber document")
    focus(seat, normal)
    check_glyphs(probe, "private-visit-does-not-change-normal-shortcuts", baseline, warm=True)
    close(seat, private)
    wait_closed(probe, private)


def check_icons(binary, server, out):
    config = PREFS + f'''"tabs.new_tab_bar_position" = "bottom"
"session.restore" = false
[panel_layout]
next_id = 1
[[panel_layout.panels]]
id = 0
name = "Tabs"
icon = "books"
color = "green"
[[panel_layout.panels.new_tab_buttons]]
url = "{server.url('Birch')}"
[[panel_layout.panels.new_tab_buttons]]
url = "{server.url('Cedar').replace('127.0.0.1', 'localhost')}"
[[panel_layout.panels.new_tab_buttons]]
container = "work"
[[panel_layout.panels.new_tab_buttons]]
url = "{server.url('Delta')}"
container = "work"
'''
    profile = out / "icon-profile"
    prefs = prepare_profile(profile, config)
    baseline = run_seat(binary, server, out / "icons", profile, lambda probe: check_shortcut_icons(probe, prefs))
    traffic = server.traffic()
    run_seat(binary, server, out / "restart", profile,
             lambda probe: check_glyphs(probe, "fresh-process-miss", baseline))
    require(server.traffic() == traffic, "render after restart caused HTTP traffic")
    session_icons = profile / "data/browser/session-icons"
    require(not list(session_icons.glob("*.png")), "disabled session restore still wrote session icons")


def timestamp_size(image):
    titles = text_positions(image, "Atlas", dimensions(RECENT_ROWS))
    if not titles:
        return None
    _, y = titles[0]
    with Image.open(image) as screen:
        crop = screen.crop((SIDEBAR_WIDTH - 52, y - 9, SIDEBAR_WIDTH - 8, y + 10)).convert("L")
    ink = crop.point(lambda gray: 255 if gray >= 115 else 0).getbbox()
    if ink:
        return ink[2] - ink[0], ink[3] - ink[1]
    return None


def measure_timestamp(probe):
    probe.navigate("Atlas", new=True)
    probe.seat.key("w", CTRL)
    open_recent(probe.seat)
    return probe.wait("closed-atlas-timestamp", timestamp_size)


def check_timestamps(binary, server, out):
    sizes = {}
    for size in ("xxs", "m", "xxl"):
        profile = out / f"font-{size}-profile"
        prepare_profile(profile, f'"sidebar.font_size" = "{size}"\n"sidebar.color_scheme" = "dark"\n')
        sizes[size] = run_seat(binary, server, out / f"font-{size}", profile, measure_timestamp)
    require(sizes["xxs"][0] < sizes["m"][0] < sizes["xxl"][0], f"timestamp widths did not scale: {sizes}")
    require(sizes["xxl"][1] > sizes["xxs"][1], f"timestamp height did not grow: {sizes}")
    return sizes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--case", choices=("icons", "timestamps"))
    args = parser.parse_args()
    args.out.mkdir(parents=True)
    with FixtureServer() as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            result = {}
            if args.case != "timestamps":
                check_icons(TARGET / "debug/browser", server, args.out)
                result["icons"] = "passed"
            if args.case != "icons":
                result["timestamps"] = check_timestamps(TARGET / "debug/browser", server, args.out)
        finally:
            server.shutdown()
    (args.out / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"PASS {result}; evidence: {args.out}")


if __name__ == "__main__":
    main()
