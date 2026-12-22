"""Check the highlight setting on screen: default, live palette, Blue and restart.

Run: python scripts/highlight_check.py OUT_DIR [--binary PATH] [--renderer pixman]

OUT_DIR must be empty. It holds the private home directory with the test palette.
"""

import argparse
import json
import time
from pathlib import Path

from PIL import Image

from config_check import filter_rows, prefs
from layout import CONFIG_ROW_ACTION, CONFIG_VALUE_REGION, PAGE_MIDDLE, SETTINGS_BUTTON
from seat import Seat, TARGET
from tab_menu_check import text_positions

HIGHLIGHT = "appearance.highlight"
GOLD = "#e6b450"
GREEN = "#5fd38a"
BLUE = "#366ffb"
MIN_PIXELS = 200


def write_palette(home, primary):
    path = home / ".config/noctalia/colors.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"mPrimary": primary, "mOnPrimary": "#0b0e14"}))


def pixel_counts(image):
    with Image.open(image) as screen:
        colors = screen.convert("RGB").getcolors(screen.width * screen.height)
    counts = {"#%02x%02x%02x" % color: count for count, color in colors}
    return {color: counts.get(color, 0) for color in (GOLD, GREEN, BLUE)}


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


def click_choice(seat, choice):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        image = seat.screenshot(f"choices-{choice}")
        positions = text_positions(image, choice, CONFIG_VALUE_REGION)
        if positions:
            seat.click(*positions[0])
            seat.move(*PAGE_MIDDLE)
            return
        time.sleep(0.3)
    raise AssertionError(f"choice {choice!r} is not visible in {image}")


def choose(seat, choice):
    seat.click(*CONFIG_ROW_ACTION)
    click_choice(seat, choice)


def open_highlight_row(seat, name, accent):
    seat.click(*SETTINGS_BUTTON)
    filter_rows(seat, HIGHLIGHT)
    wait_accent(seat, name, accent)


def require_saved(seat, expected):
    saved = prefs(seat).get(HIGHLIGHT)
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
