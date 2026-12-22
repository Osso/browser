"""Check the highlight setting on screen: default, live palette, Blue and restart.

Run: python scripts/highlight_check.py OUT_DIR [--binary PATH] [--renderer pixman]

OUT_DIR must be empty. It holds the private home directory with the test palette.
"""

import argparse
import json
import time
import tomllib
from pathlib import Path

from PIL import Image

from config_check import filter_rows
from layout import CONFIG_FILTER, CONFIG_ROW_ACTION, CONFIG_VALUE_LEFT, PAGE_MIDDLE, PAGE_X, PAGE_Y, seat_px
from seat import Seat, TARGET

HIGHLIGHT = "appearance.highlight"
GOLD = "#e6b450"
GREEN = "#5fd38a"
BLUE = "#366ffb"
# The edge of the page's focused search field has more.
MIN_PIXELS = 900
# A focused field's edge is three parts accent to one part of the field's grey.
FIELD_GREY = 30
CHOICES = {
    choice: (CONFIG_VALUE_LEFT + seat_px(offset), CONFIG_ROW_ACTION[1])
    for choice, offset in (("system", 33), ("blue", 94))
}


def write_palette(home, primary):
    path = home / ".config/noctalia/colors.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"mPrimary": primary, "mOnPrimary": "#0b0e14"}))


def field_edge(accent):
    return [FIELD_GREY + 0.75 * (part - FIELD_GREY) for part in bytes.fromhex(accent[1:])]


def pixel_counts(image):
    with Image.open(image) as screen:
        # The address field above the page can show the accent too.
        page = screen.convert("RGB").crop((PAGE_X, PAGE_Y, screen.width, screen.height))
        colors = page.getcolors(page.width * page.height)
    return {
        accent: sum(count for count, color in colors
                    if all(abs(a - b) <= 2 for a, b in zip(color, field_edge(accent))))
        for accent in (GOLD, GREEN, BLUE)
    }


def wait_accent(seat, name, expected, timeout=15):
    deadline = time.monotonic() + timeout
    while True:
        counts = pixel_counts(seat.screenshot(name))
        others = [count for color, count in counts.items() if color != expected]
        if counts[expected] >= MIN_PIXELS and not any(others):
            print(f"PASS {name}: {counts}", flush=True)
            return
        if time.monotonic() >= deadline:
            raise AssertionError(f"{name}: expected only {expected}, got {counts}")
        time.sleep(0.3)


def wait_config_page(seat, timeout=15):
    # An empty tab is white where the settings page is dark.
    deadline = time.monotonic() + timeout
    while True:
        with Image.open(seat.screenshot("settings-page")) as screen:
            if max(screen.convert("RGB").getpixel(PAGE_MIDDLE)) < 100:
                return
        if time.monotonic() >= deadline:
            raise AssertionError("about:config did not open")
        time.sleep(0.2)


def choose(seat, choice):
    seat.click(*CONFIG_ROW_ACTION)
    seat.click(*CHOICES[choice])
    # The focused field's border is the highlight this check measures.
    seat.click(*CONFIG_FILTER)


def open_highlight_row(seat, name, accent):
    # The Agent build has no Settings button.
    seat.navigate("about:config")
    wait_config_page(seat)
    filter_rows(seat, HIGHLIGHT)
    wait_accent(seat, name, accent)


def require_saved(seat, expected):
    # The desktop and Agent builds use different profile directories.
    files = list((seat.out / "config").glob("browser*/prefs.toml"))
    saved = tomllib.loads(files[0].read_text()).get(HIGHLIGHT) if files else None
    if saved != expected:
        raise AssertionError(f"saved highlight is {saved!r}, not {expected!r}")
    print(f"PASS saved highlight: {saved!r}", flush=True)


def first_launch(seat, home):
    time.sleep(3)
    open_highlight_row(seat, "default-follows-palette", GOLD)
    require_saved(seat, None)
    write_palette(home, GREEN)
    wait_accent(seat, "palette-change-is-live", GREEN)
    choose(seat, "blue")
    wait_accent(seat, "blue-applies-at-once", BLUE)
    require_saved(seat, "blue")
    write_palette(home, GOLD)
    time.sleep(3)
    wait_accent(seat, "blue-overrides-palette-change", BLUE)


def second_launch(seat):
    time.sleep(3)
    open_highlight_row(seat, "blue-survives-restart", BLUE)
    choose(seat, "system")
    wait_accent(seat, "system-uses-current-palette", GOLD)
    require_saved(seat, None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    parser.add_argument("--renderer", default="gles2")
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error("OUT_DIR must be empty so the first launch uses default preferences")
    home = out / "home"
    write_palette(home, GOLD)
    app = [str(args.binary.resolve())]
    options = {"env": {"HOME": str(home)}, "renderer": args.renderer}
    with Seat(app, out, **options) as seat:
        first_launch(seat, home)
    (out / "app.log").rename(out / "first-launch.log")
    with Seat(app, out, **options) as seat:
        second_launch(seat)


if __name__ == "__main__":
    main()
