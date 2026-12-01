"""Exercise Reopen in over a native web page with 18 named containers.

Run: BROWSER_SEAT_TEXT_SCALE=1.35 python scripts/reopen_overflow_check.py OUT
Build the browser and the vpointer example first. OUT must not exist.
"""

import argparse
import json
import re
from pathlib import Path

from PIL import Image

from layout import TEXT_SCALE
from seat import TARGET, Seat, serve_fixtures
from sidebar_check import Check, words

OUTPUT_SCALE = 13 / 12
NAMES = "Amber Birch Cedar Delta Elm Frost Grove Hazel Jasper Jade Kale Lime Mango Nutmeg Olive Plum Quartz Zenith".split()
FIRST, LAST = NAMES[0], NAMES[-1]
TABS = {1: ("Atlas", "ff99ee"), 13: ("Bottom", "99eeff")}
INTERNAL_TAB = "Controls"
ANCHOR_X = 100
SIDEBAR = (0, 55, 155, 620)
ROOT_MENU = (ANCHOR_X, 0, 276, 720)
SUBMENU = (376, 0, 300, 720)


def container_id(name):
    return f"overflow-{name.lower()}"


def write_fixtures(out):
    fixtures = out / "fixtures"
    fixtures.mkdir(parents=True)
    for name, background in TABS.values():
        (fixtures / f"{name}.html").write_text(
            f'<!doctype html><title>{name}</title><body style="background:#{background}">'
        )
    config = out / "config/browser"
    config.mkdir(parents=True)
    containers = "\n".join(
        f'[[container]]\nid = "{container_id(name)}"\nname = "{name}"\n'
        'color = "orange"\nicon = "fingerprint"\n'
        for name in NAMES
    )
    (config / "containers.toml").write_text(containers)
    return fixtures


def seed_tabs(out, base):
    tabs = [{"id": index, "panel": "tabs", "url": "", "title": "Spare"} for index in range(1, 14)]
    for index, (name, _) in TABS.items():
        tabs[index - 1].update(title=name, url=f"{base}/{name}.html")
    tabs[-2].update(title=INTERNAL_TAB, url="about:config")
    window = {"active_panel": "tabs", "active_tab": 1, "tabs": tabs,
              "panels": [{"id": "tabs", "active_tab": 1}]}
    data = out / "data/browser"
    data.mkdir(parents=True)
    (data / "session.json").write_text(json.dumps({"windows": [window]}))


class ReopenCheck(Check):
    def locate(self, stage, label, box):
        def match(image):
            entries = words(image, box, factor=2)
            self.observe(image, words=entries)
            return next(((x + 5, y) for text, x, y in entries if text == label), None)

        return self.wait(stage, match)

    def tab_row(self, name):
        _, (_, y) = self.locate(f"{name}-tab", name, SIDEBAR)
        return ANCHOR_X, y

    def activate_web_tab(self, row, name, background):
        self.seat.click(*row)
        # Sample under the submenu to confirm the selected WebKit surface is visible.
        self.wait(f"{name}-native-page", lambda image: page_matches(image, (440, 200), background))

    def open_reopen_in(self, row, *, click):
        self.seat.click(*row, button="right")
        _, trigger = self.locate("reopen-in-parent", "Reopen", ROOT_MENU)
        open_menu = self.seat.click if click else self.seat.move
        open_menu(*trigger)
        return trigger[1]

    def select_destination(self, name, tab, destination, action_log_start):
        _, point = self.locate(f"{name}-select-{destination}", destination, SUBMENU)
        self.seat.click(*point)
        event = f'ContainerChanged {{ tab: {tab}, container: Some("{container_id(destination)}") }}'
        self.wait(f"{name}-changed-to-{destination}",
                  lambda _: event in self.engine_log()[action_log_start:] or None)
        print(f"PASS {name} ({point[0]}, {point[1]}): {event}", flush=True)

    def engine_log(self):
        return (self.seat.out / "app.log").read_text()

    def engine_tab(self, name):
        uri = re.search(rf'Uri \{{ tab: (\d+), uri: "http://127\.0\.0\.1:\d+/{name}\.html" \}}',
                        self.engine_log())
        return uri[1] if uri else None


def page_matches(path, point, background):
    with Image.open(path) as image:
        return True if image.getpixel(point)[:3] == tuple(bytes.fromhex(background)) else None


def submenu_words(image):
    return {text for text, *_ in words(image, SUBMENU, factor=2)}


def check_overflow(check, row, name, *, click):
    trigger_y = check.open_reopen_in(row, click=click)
    image, _ = check.locate(f"{name}-first-before-scroll", FIRST, SUBMENU)
    initial = submenu_words(image)
    assert LAST not in initial, f"{LAST} is already visible: {image}"
    check.seat.move(440, trigger_y)
    check.seat.scroll(24)
    image, _ = check.locate(f"{name}-last-after-scroll", LAST, SUBMENU)
    missing = set(NAMES) - (initial | submenu_words(image))
    assert not missing, f"named containers not shown: {sorted(missing)}; see {image.parent}"
    check.seat.scroll(-24)
    check.locate(f"{name}-top-after-scroll", "New", (376, 0, 160, 50))


def check_nonactive_controls(check):
    name, _ = TABS[13]
    assert check.engine_tab(name) is None, f"{name} loaded before its menu opened"
    check_overflow(check, check.tab_row(name), "unloaded", click=True)
    check.seat.key("Escape")
    assert check.engine_tab(name) is None, f"opening {name}'s menu loaded the tab"
    print("PASS restored unloaded HTTP tab: all 18 containers, no tab load", flush=True)

    check.open_reopen_in(check.tab_row(INTERNAL_TAB), click=True)
    image, (_, y) = check.locate("about-config-window-rows", "New", SUBMENU)
    # Crop the disabled row separately so OCR does not skip its dim text.
    second_row = [text for text, *_ in words(image, (391, y + 20, 257, 38), factor=2, psm=7)]
    assert second_row == ["Reopen", "in", "private", "window"], (second_row, image)
    # Below the menu and its shadow, the surrounding native page is unobstructed.
    assert page_matches(image, (440, y + 130), TABS[1][1]), f"unexpected container block: {image}"
    check.seat.key("Escape")
    print("PASS about:config tab: window rows only; no clipped container block", flush=True)


def exercise_tab(check, name, background, edge):
    click = edge == "bottom"
    row = check.tab_row(name)
    assert (row[1] < 150 if edge == "top" else row[1] > 600), (name, row)
    check.activate_web_tab(row, name, background)
    tab = check.engine_tab(name)
    assert tab is not None, f"no WebKit tab ID for {name}"
    start = len(check.engine_log())
    check_overflow(check, row, name, click=click)
    check.select_destination(name, tab, FIRST, start)
    start = len(check.engine_log())
    trigger_y = check.open_reopen_in(row, click=click)
    check.locate(f"{name}-second-container", NAMES[1], SUBMENU)
    check.seat.move(440, trigger_y)
    check.seat.scroll(24)
    check.select_destination(name, tab, LAST, start)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    if TEXT_SCALE != 1.35:
        parser.error("use BROWSER_SEAT_TEXT_SCALE=1.35")
    out = args.out.resolve()
    out.mkdir()
    fixtures = write_fixtures(out)
    with serve_fixtures(fixtures) as server:
        try:
            seed_tabs(out, f"http://127.0.0.1:{server.server_port}")
            with Seat([str(args.binary.resolve())], out, scale=OUTPUT_SCALE,
                      env={"RUST_LOG": "browser=debug,warn"}) as seat:
                seat.wait_for_window("browser")
                check = ReopenCheck(seat, None)
                try:
                    check.wait("native-background", lambda image: page_matches(image, (440, 200), TABS[1][1]))
                    check_nonactive_controls(check)
                    for edge, (name, background) in zip(("top", "bottom"), TABS.values()):
                        exercise_tab(check, name, background, edge)
                finally:
                    (out / "observations.json").write_text(json.dumps(check.observations, indent=2))
        finally:
            server.shutdown()
    print("PASS: 18 named containers at text scale 1.35 and output scale 13/12")


if __name__ == "__main__":
    main()
