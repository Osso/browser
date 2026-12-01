"""Check sidebar scrollbar visibility and scrolling in a private fractional-scale seat.

Run: BROWSER_SEAT_TEXT_SCALE=1.35 python scripts/tab_scrollbar_check.py OUT
Build the browser and the vpointer example first. OUT must not exist.
"""

import argparse
import json
from itertools import groupby
from pathlib import Path

from PIL import Image

from layout import BASE_STYLE, SCREEN_HEIGHT, TEXT_SCALE
from seat import TARGET, Seat, serve_fixtures
from sidebar_check import Check, require, words

OUTPUT_SCALE = 13 / 12
SCALE = TEXT_SCALE * OUTPUT_SCALE
SIDEBAR_WIDTH = round(BASE_STYLE["SIDEBAR_WIDTH"] * SCALE)
FAVICON_X = round(SCALE * sum(BASE_STYLE[key] for key in ("MARGIN", "TAB_PADDING", "FAV_MARGIN"))
                  + SCALE * BASE_STYLE["FAVICON"] / 2)
TAB_TOP = round(SCALE * (BASE_STYLE["NAV_HEIGHT"] + 2 * BASE_STYLE["PINNED_SIZE"]))
TITLES = ("Atlas", "Birch", "Spare", "Zenith")
CTRL = ("ctrl",)
MIN_THUMB_LENGTH = 20


def seed_tabs(out, base, count, *, folded, show):
    config = out / "config/browser"
    config.mkdir(parents=True)
    prefs = '"sidebar.show_scrollbar" = true\n' if show else ""
    (config / "prefs.toml").write_text(prefs)
    data = out / "data/browser"
    data.mkdir(parents=True)
    pins = [{"id": index, "panel": "tabs", "url": "", "title": "Pinned", "pinned": True}
            for index in range(1, 10)]
    rows = [{"id": index + 10, "panel": "tabs", "url": "", "title": "Spare"}
            for index in range(count)]
    rows[0].update(title="Atlas", url=f"{base}/appearance.html?name=Atlas")
    rows[1].update(title="Birch", folded=folded)
    if count > 2:
        for row in rows[2:]:
            row["parent"] = rows[1]["id"]
        rows[-1].update(custom_title="Zenith", url=f"{base}/appearance.html?name=Ember")
    window = {"active_panel": "tabs", "active_tab": 10, "tabs": pins + rows,
              "panels": [{"id": "tabs", "active_tab": 10}]}
    (data / "session.json").write_text(json.dumps({"windows": [window]}))


def visible_rows(path):
    box = (round(30 * SCALE), TAB_TOP, round(110 * SCALE), SCREEN_HEIGHT - TAB_TOP - 10)
    return {word: (x, y) for word, x, y in words(path, box) if word in TITLES}


def thumb_length(path):
    # The default plain thumb is dark neutral gray and spans part of the right edge.
    # A continuous run excludes isolated dividers, edge pixels and text.
    with Image.open(path) as image:
        left = SIDEBAR_WIDTH - round(10 * SCALE)
        strip = image.crop((left, TAB_TOP, SIDEBAR_WIDTH, SCREEN_HEIGHT - 5)).convert("RGB")
    return max(gray_run(strip, column) for column in range(strip.width))


def gray_run(strip, column):
    colors = (strip.getpixel((column, y)) for y in range(strip.height))
    gray = (82 <= red <= 140 and red == green == blue for red, green, blue in colors)
    return max((sum(1 for _ in run) for match, run in groupby(gray) if match), default=0)


def wait_rows(check, stage, *, present, absent=()):
    def matches(image):
        rows = visible_rows(image)
        return rows if set(present) <= rows.keys() and not set(absent) & rows.keys() else None

    image, rows = check.wait(stage, matches)
    check.observe(image, rows=rows, thumb_length=thumb_length(image))
    return image, rows


def require_no_thumb(path):
    length = thumb_length(path)
    require(length < MIN_THUMB_LENGTH, f"unexpected scrollbar: {length}px at {path}")


def wheel_to_row(check, stage, title, steps):
    def scroll_until_visible(image):
        require_no_thumb(image)
        rows = visible_rows(image)
        if title in rows:
            return rows
        check.seat.scroll(steps)
        return None

    image, rows = check.wait(stage, scroll_until_visible, timeout=20)
    check.observe(image, rows=rows, thumb_length=thumb_length(image))


def check_hidden_overflow(check, image):
    require_no_thumb(image)
    check.seat.move(SIDEBAR_WIDTH // 2, SCREEN_HEIGHT // 2)
    wheel_to_row(check, "wheel-reveals-last-tab", "Zenith", 20)
    wheel_to_row(check, "wheel-returns-to-top", "Atlas", -20)
    check.seat.move(600, 300)
    check.seat.key("9", CTRL)
    last, _ = wait_rows(check, "keyboard-reveals-last-tab", present=("Zenith",), absent=("Atlas",))
    require_no_thumb(last)
    check.wait("keyboard-activates-last-page", lambda image: page_matches(image, (81, 51, 33)))


def page_matches(path, color):
    with Image.open(path) as image:
        return image.getpixel((600, 300))[:3] == color or None


def check_opt_in(check, image, rows):
    require_no_thumb(image)
    branch = (FAVICON_X, rows["Birch"][1])
    check.seat.click(*branch)
    check.seat.move(600, 300)
    opened, _ = wait_rows(check, "opt-in-branch-expanded", present=("Spare",))
    require(thumb_length(opened) >= MIN_THUMB_LENGTH, f"no scrollbar on overflow: {opened}")
    check.seat.click(*branch)
    check.seat.move(600, 300)
    shrunk, _ = wait_rows(check, "opt-in-branch-collapsed", present=("Atlas", "Birch"), absent=("Spare",))
    require_no_thumb(shrunk)


def run_case(out, binary, base, *, count, show):
    seed_tabs(out, base, count, folded=show, show=show)
    with Seat([str(binary)], out, scale=OUTPUT_SCALE) as private:
        private.wait_for_window("browser")
        check = Check(private, base)
        try:
            hidden = ("Zenith", "Spare") if show or count == 2 else ("Zenith",)
            first, rows = wait_rows(check, "initial-tabs", present=("Atlas", "Birch"), absent=hidden)
            if show:
                check_opt_in(check, first, rows)
            elif count > 2:
                check_hidden_overflow(check, first)
            else:
                require_no_thumb(first)
        finally:
            (out / "observations.json").write_text(json.dumps(check.observations, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    if TEXT_SCALE != 1.35:
        parser.error("use BROWSER_SEAT_TEXT_SCALE=1.35")
    out = args.out.resolve()
    out.mkdir()
    with serve_fixtures() as server:
        base = f"http://127.0.0.1:{server.server_port}"
        try:
            for case, count, show in (("short", 2, False), ("overflow", 30, False), ("opt-in", 30, True)):
                run_case(out / case, args.binary.resolve(), base, count=count, show=show)
                print(f"{case}: PASS", flush=True)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
