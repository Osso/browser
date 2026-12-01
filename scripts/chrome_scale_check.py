"""Check physical chrome and page sizes on a private 13/12 output.

Run: BROWSER_SEAT_TEXT_SCALE=1.35 python chrome_scale_check.py OUT [--binary PATH]
Run without BROWSER_SEAT_TEXT_SCALE to check the normal-size baseline.
"""

import argparse
import json
import re
import time
from pathlib import Path

from PIL import Image, ImageChops

from layout import TEXT_SCALE, style_constants
from seat import TARGET, Seat, serve_fixtures

OUTPUT_SCALE = 13 / 12
MARKERS = {"main": (255, 0, 255), "child": (0, 255, 255)}
# The live Firefox screenshot provides the physical targets at 1.35. The
# baseline constrains the size-1.0 path independently of the Rust tokens.
EXPECTED = {
    1.0: {"sidebar": 220, "toolbar": 43, "address": 35, "tab_pitch": 35},
    1.35: {"sidebar": 297, "toolbar": 58, "address": 47, "tab_pitch": 47},
}
S = style_constants()
CONTAINER = '''[[container]]
id = "scaled"
name = "Scaled"
color = "orange"
icon = "fingerprint"
sites = ["localhost"]
'''


def fixture(out):
    for name, color in MARKERS.items():
        marker = f"rgb{color}"
        (out / f"{name}.html").write_text(f"""<!doctype html><meta charset=utf-8>
<title>H {name.title()}</title><body style="margin:0;background:white;font:16px sans-serif">
<div style="margin:40px;width:100px;height:24px;background:{marker}"></div>
<div style="margin:40px">HATLAS HATLAS HATLAS</div>
<a style="margin-left:40px" href="child.html" target="_blank">Open Child</a>""")


def image_at(seat, name):
    with Image.open(seat.screenshot(name)) as image:
        return image.convert("RGB")


def color_box(image, color):
    channels = ImageChops.difference(image, Image.new("RGB", image.size, color)).split()
    different = ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2])
    return different.point(lambda value: 255 if value == 0 else 0).getbbox()


def wait_for_pixels(seat, name, color):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        image = image_at(seat, name)
        if bounds := color_box(image, color):
            return image, bounds
        time.sleep(.2)
    raise AssertionError(f"No {color} pixels in {seat.out / (name + '.png')}")


def navigate(seat, url):
    seat.key("l", ("ctrl",))
    seat.type(url)
    seat.key("Return")


def assert_near(label, actual, expected, tolerance=2):
    assert abs(actual - expected) <= tolerance, f"{label}: {actual} px, expected {expected} ±{tolerance} px"
    print(f"PASS {label}: {actual} physical px (target {expected})", flush=True)


def measure_chrome(image):
    toolbar = color_box(image.crop((0, 0, image.width, 105)), (57, 56, 60))
    assert toolbar, "Toolbar background not visible"
    sidebar, top, _, bottom = toolbar
    field_x = image.width - 140
    # Count the visible rim and fill, not the one-level antialias fringe below them.
    background = (57, 56, 60)
    field_rows = [y for y in range(top, bottom)
                  if max(abs(a - b) for a, b in zip(image.getpixel((field_x, y)), background)) >= 8]
    assert field_rows, "Address field not visible"
    return {"sidebar": sidebar, "toolbar": bottom - top, "address": field_rows[-1] - field_rows[0] + 1}


def measure_tab_pitch(image):
    start = S["SIDEBAR_TOP"] + S["NAV_HEIGHT"] + S["MARGIN"]
    pitch = S["TAB_HEIGHT"] + S["MARGIN"]
    first, second = (favicon_top(image, start + index * pitch, pitch) for index in range(2))
    return second - first


def favicon_top(image, top, pitch):
    left, y = point(S["MARGIN"] + S["TAB_PADDING"], top)
    right, bottom = point(S["FAVICON"] + 2 * S["FAV_MARGIN"], top + pitch)
    badge = image.crop((left, y, right, bottom)).convert("L")
    ink = badge.point(lambda value: 255 if value >= 135 else 0).getbbox()
    assert ink, f"No favicon in row starting at {y}"
    return y + ink[1]


def point(x, y):
    return round(x * TEXT_SCALE * OUTPUT_SCALE), round(y * TEXT_SCALE * OUTPUT_SCALE)


def capture(seat, url):
    image, _ = wait_for_pixels(seat, "new-tab", (255, 255, 255))
    chrome = measure_chrome(image)
    navigate(seat, url + "/main.html")
    _, main = wait_for_pixels(seat, "main", MARKERS["main"])
    # The fixture link starts 40 CSS px from the left, below the marker.
    dx, dy = point(42, 136)
    seat.click(main[0] + dx, main[1] + dy)
    seat.move(920, 510)
    image, child = wait_for_pixels(seat, "child", MARKERS["child"])
    chrome["tab_pitch"] = measure_tab_pitch(image)
    for label, pixels in chrome.items():
        assert_near(label, pixels, EXPECTED[TEXT_SCALE][label],
                    tolerance=0 if label in ('toolbar', 'address') else 2)
    replacement = capture_replacement(seat, url)
    markers = {"main page": main, "page-opened tab": child, "container replacement": replacement}
    for label, box in markers.items():
        assert_near(label, box[2] - box[0], round(100 * TEXT_SCALE * OUTPUT_SCALE))
    return {"chrome": chrome, "markers": markers}


def capture_replacement(seat, url):
    navigate(seat, url.replace("127.0.0.1", "localhost") + "/main.html")
    _, marker = wait_for_pixels(seat, "container", MARKERS["main"])
    log = (seat.out / "app.log").read_text()
    changed = r'ContainerChanged \{ tab: \d+, container: Some\("scaled"\) \}'
    assert re.search(changed, log), log[-2000:]
    return marker


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    if TEXT_SCALE not in EXPECTED:
        parser.error("use BROWSER_SEAT_TEXT_SCALE=1.0 or 1.35")
    out = args.out.resolve()
    files = out / "fixtures"
    files.mkdir(parents=True)
    fixture(files)
    profile = out / "config/browser"
    profile.mkdir(parents=True)
    (profile / "containers.toml").write_text(CONTAINER)
    with serve_fixtures(files) as server:
        try:
            with Seat([str(args.binary.resolve())], out, scale=OUTPUT_SCALE,
                      env={"RUST_LOG": "browser=debug,warn"}) as seat:
                seat.wait_for_window("browser")
                result = capture(seat, f"http://127.0.0.1:{server.server_port}")
        finally:
            server.shutdown()
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
