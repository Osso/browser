"""Measure sidebar header alignment on a private Wayland seat at output scale 13/12.

Run at BROWSER_SEAT_TEXT_SCALE=1.0 and 1.35 with a distinct OUT directory:
    python scripts/sidebar_header_check.py OUT [--binary PATH] [--measure-only]
"""

import argparse
import json
import time
from itertools import pairwise
from pathlib import Path

from chrome_scale_check import measure_chrome, wait_for_pixels
from layout import TEXT_SCALE
from seat import TARGET, Seat

HEADER = (50, 50, 50)
TOOLBAR = (57, 56, 60)
WHITE = (255, 255, 255)
EXPECTED = {
    1.0: {
        "sidebar": 220,
        "toolbar": 43,
        "address": 35,
        "page": (222, 46),
        "pitch": 35,
        "rail": 37,
    },
    1.35: {
        "sidebar": 297,
        "toolbar": 58,
        "address": 47,
        "page": (299, 61),
        "pitch": 48,
        "rail": 50,
    },
}
MODES = {
    "inline": "",
    "wrap": '"sidebar.nav_inline" = false\n',
    "two-rows": '"sidebar.nav_inline" = false\n"sidebar.hide_empty_panels" = false\n',
    "left": '"sidebar.nav_mode" = "vertical"\n',
    "right": '"sidebar.nav_mode" = "vertical"\n"sidebar.nav_side" = "right"\n',
    "hidden": '"sidebar.nav_mode" = "hidden"\n',
}


def write_prefs(out, mode):
    profile = out / "config/browser"
    profile.mkdir(parents=True)
    count = 7 if mode == "two-rows" else 1
    prefs = """
"sidebar.nav_layout" = "panels settings"
"sidebar.subpanel_history" = false
"sidebar.subpanel_bookmarks" = false
"sidebar.subpanel_recently_closed" = false
"sidebar.nav_counts" = false
""" + MODES[mode]
    prefs += f"[panel_layout]\nnext_id = {count}\n"
    prefs += "".join(
        f'[[panel_layout.panels]]\nid = {index}\nname = "Panel {index}"\ncolor = "red"\n'
        for index in range(count)
    )
    (profile / "prefs.toml").write_text(prefs)


def optical_center(image, box, background):
    left, top, right, bottom = box
    pixels = image.load()
    ink = []
    for y in range(top, bottom):
        for x in range(left, right):
            pixel = pixels[x, y]
            # Ignore coloured panel icons and dim button shadows.
            weight = sum(pixel) - sum(background)
            if max(pixel) - min(pixel) <= 5 and weight >= 120:
                ink.append((x + 0.5, y + 0.5, weight))
    assert ink, f"No icon in {box}"
    total = sum(weight for _, _, weight in ink)
    return (
        sum(x * weight for x, _, weight in ink) / total,
        sum(y * weight for _, y, weight in ink) / total,
    )


def panel_ink_rows(image, width, bottom):
    pixels = image.load()
    rows = [
        y
        for y in range(bottom)
        if any(
            r >= 110 and r - b >= 50 for r, _, b in (pixels[x, y] for x in range(width))
        )
    ]
    assert len(rows) >= 2, "No red panel icons"
    last_first, first_second = max(pairwise(rows), key=lambda pair: pair[1] - pair[0])
    assert first_second - last_first > 20, f"No gap between panel rows: {rows}"
    return rows[0], first_second


def measure(image, mode):
    result = measure_chrome(image)
    sidebar, toolbar = result["sidebar"], result["toolbar"]
    result["page"] = (
        next(
            x for x in range(sidebar, sidebar + 32) if image.getpixel((x, 200)) == WHITE
        ),
        next(
            y
            for y in range(toolbar, toolbar + 32)
            if image.getpixel((sidebar + 32, y)) == WHITE
        ),
    )
    if mode in {"left", "right", "hidden"}:
        rail = [x for x in range(sidebar) if image.getpixel((x, 160)) == HEADER]
        result["rail"] = (rail[0], rail[-1] + 1) if rail else None
        if mode == "hidden":
            result["header_visible"] = any(
                image.getpixel((sidebar - 1, y)) == HEADER for y in range(toolbar)
            )
        return result
    header_rows = [y for y in range(140) if image.getpixel((sidebar - 1, y)) == HEADER]
    assert header_rows, "No horizontal sidebar header"
    bottom = header_rows[-1] + 1
    result["header"] = (header_rows[0], bottom)
    result["gear"] = optical_center(image, (0, 0, sidebar, bottom), HEADER)
    # The first main-toolbar slot contains only Back. Stop before Forward.
    result["back"] = optical_center(
        image, (sidebar, 0, sidebar + toolbar - 4, toolbar), TOOLBAR
    )
    if mode == "two-rows":
        result["panel_rows"] = panel_ink_rows(image, sidebar, bottom)
    return result


def check(mode, result):
    expected = EXPECTED[TEXT_SCALE]
    for key in ("sidebar", "toolbar", "address", "page"):
        assert result[key] == expected[key], f"{mode} {key}: {result}"
    sidebar, toolbar = result["sidebar"], result["toolbar"]
    match mode:
        case "left" | "right":
            width = expected["rail"]
            rail = (0, width) if mode == "left" else (sidebar - width, sidebar)
            assert result["rail"] == rail, f"{mode} rail: {result}"
        case "hidden":
            assert result["rail"] is None, result
            assert not result["header_visible"], result
        case "two-rows":
            pitch = expected["pitch"]
            first, second = result["panel_rows"]
            assert second - first == pitch, result
            top, bottom = result["header"]
            assert top == 0 and abs(bottom - toolbar - pitch) <= 1, result
            assert abs(result["gear"][1] - result["back"][1] - pitch) <= 1, result
        case _:
            assert result["header"] == (0, toolbar), result
            assert abs(result["gear"][1] - result["back"][1]) <= 1, result


def check_wrapped_gear(seat, center):
    seat.click(*map(round, center))
    seat.move(900, 500)
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        screenshot = seat.screenshot("settings")
        if seat.find_text(screenshot, "Preferences"):
            return
    raise AssertionError(f"The second-row gear did not open Preferences: {screenshot}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    parser.add_argument("--measure-only", action="store_true")
    args = parser.parse_args()
    if TEXT_SCALE not in EXPECTED:
        parser.error("set BROWSER_SEAT_TEXT_SCALE to 1.0 or 1.35")
    results = {}
    out = args.out.resolve()
    for mode in MODES:
        write_prefs(out / mode, mode)
        with Seat([str(args.binary.resolve())], out / mode, scale=13 / 12) as seat:
            seat.wait_for_window("browser")
            image, _ = wait_for_pixels(seat, "chrome", WHITE)
            results[mode] = measure(image, mode)
            print(f"{TEXT_SCALE:g} {mode}: {results[mode]}", flush=True)
            if mode == "two-rows":
                check_wrapped_gear(seat, results[mode]["gear"])
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    if not args.measure_only:
        for mode, result in results.items():
            check(mode, result)


if __name__ == "__main__":
    main()
