"""Check physical chrome and page sizes on a private 13/12 output.

Run: BROWSER_SEAT_TEXT_SCALE=1.35 python chrome_scale_check.py OUT [--binary PATH]
Run without BROWSER_SEAT_TEXT_SCALE to check the normal-size baseline.
"""

import argparse
import json
import re
import time
from itertools import groupby, pairwise
from pathlib import Path

from layout import TEXT_SCALE, style_constants
from PIL import Image, ImageChops
from seat import TARGET, Seat, serve_fixtures

OUTPUT_SCALE = 13 / 12
MARKERS = {"main": (255, 0, 255), "child": (0, 255, 255)}
SAMPLE_ROWS = 5
INTERFACE_PERCENT = 130
PIN_COUNT = 9  # Six cells fit across the sidebar at both text factors.
# The live Firefox screenshot provides the physical targets at 1.35. The
# baseline constrains the size-1.0 path independently of the Rust tokens.
EXPECTED = {
    1.0: {"sidebar": 220, "toolbar": 43, "address": 35, "tab_pitch": 35, "tab_plate": 34},
    1.35: {"sidebar": 297, "toolbar": 58, "address": 47, "tab_pitch": 47, "tab_plate": 45},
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


def seed_tab_rows(out, url, pin_count):
    # The first five unpinned rows have identical unloaded globes; the last
    # row is active. This avoids comparing icons at different tree depths or
    # with different active/unloaded colors.
    tabs = [{"id": i + 1, "panel": "tabs", "url": url + f"?row={i}",
             "title": "H Main", "pinned": i < pin_count}
            for i in range(pin_count + SAMPLE_ROWS + 1)]
    active = tabs[-1]["id"]
    window = {"active_panel": "tabs", "active_tab": active, "tabs": tabs,
              "panels": [{"id": "tabs", "active_tab": active}]}
    data = out / "data/browser"
    data.mkdir(parents=True)
    (data / "session.json").write_text(json.dumps({"windows": [window]}))
    (data / "site-zoom.json").write_text(json.dumps({"127.0.0.1": 1.2}))


def measure_tab_pitches(image, pin_count):
    start = S["SIDEBAR_TOP"] + S["NAV_HEIGHT"] + S["MARGIN"]
    if pin_count:
        start += 2 * (S["PINNED_SIZE"] + S["GRID_GAP"])
    # Scan the entire icon column continuously, without using expected pitch
    # to position one crop per row. Exclude the unread dots and title ink.
    icon_left = S["MARGIN"] + S["TAB_PADDING"] + S["FAV_MARGIN"]
    left, top = point(icon_left, start)
    right, _ = point(icon_left + S["FAVICON"], 0)
    strip = image.crop((left, top, right, image.height)).convert("L")
    pixels = strip.load()
    # 70 includes the dim, antialiased unloaded globe but excludes the dark plate.
    ink = (max(pixels[x, y] for x in range(strip.width)) >= 70
           for y in range(strip.height))
    spans = []
    for visible, rows in groupby(enumerate(ink), key=lambda row: row[1]):
        if visible:
            ys = [y + top for y, _ in rows]
            if len(ys) >= point(0, S["FAVICON"] / 2)[1]:
                spans.append((ys[0], ys[-1] + 1))
    assert len(spans) >= SAMPLE_ROWS + 1, f"Missing favicon rows: {spans}"
    sample = spans[:SAMPLE_ROWS]
    assert len({bottom - top for top, bottom in sample}) == 1, sample
    pitches = [b[0] - a[0] for a, b in pairwise(sample)]
    plate = measure_tab_plate(image, spans[SAMPLE_ROWS])
    return {"favicon_spans": sample, "pitches": pitches, "plate": plate}


def measure_tab_plate(image, icon):
    # Along this column the selected row has no text or controls. The accent
    # tints its fill and both edges; the shadow and sidebar around it are gray.
    x, _ = point(125, 0)
    center = sum(icon) // 2

    def filled(y):
        pixel = image.getpixel((x, y))
        return max(pixel) - min(pixel) >= 5

    assert filled(center), "Active tab plate not visible"
    top = next(y + 1 for y in range(center, -1, -1) if not filled(y))
    bottom = next(y for y in range(center, image.height) if not filled(y))
    return (top, bottom)


def capture_tab_rows(out, binary, url, pin_count):
    seed_tab_rows(out, url + "/main.html", pin_count)
    with Seat([str(binary)], out, scale=OUTPUT_SCALE) as seat:
        seat.wait_for_window("browser")
        seat.move(920, 510)
        image, marker = wait_for_pixels(seat, "rows", MARKERS["main"])
        assert_near("saved 120% zoom", marker[2] - marker[0], round(120 * OUTPUT_SCALE))
        return measure_tab_pitches(image, pin_count)


def point(x, y):
    return round(x * TEXT_SCALE * OUTPUT_SCALE), round(y * TEXT_SCALE * OUTPUT_SCALE)


def capture(seat, url):
    image, _ = wait_for_pixels(seat, "new-tab", (255, 255, 255))
    chrome = measure_chrome(image)
    seat.navigate(url + "/main.html")
    _, main = wait_for_pixels(seat, "main", MARKERS["main"])
    # The fixture link starts 40 CSS px from the left, below the marker.
    dx, dy = point(42, 136)
    seat.click(main[0] + dx, main[1] + dy)
    seat.move(920, 510)
    _, child = wait_for_pixels(seat, "child", MARKERS["child"])
    for label, pixels in chrome.items():
        assert_near(
            label,
            pixels,
            EXPECTED[TEXT_SCALE][label],
            tolerance=0 if label in ("toolbar", "address") else 2,
        )
    replacement = capture_replacement(seat, url)
    markers = {
        "main page": main,
        "page-opened tab": child,
        "container replacement": replacement,
    }
    for label, box in markers.items():
        assert_near(label, box[2] - box[0], round(100 * TEXT_SCALE * OUTPUT_SCALE))
    return {"chrome": chrome, "markers": markers}


def check_interface_size(out, binary, url, normal):
    """The user's interface size resizes the chrome and leaves page zoom alone."""
    profile = out / "config/browser"
    profile.mkdir(parents=True)
    (profile / "prefs.toml").write_text(f'"appearance.interface_size" = {INTERFACE_PERCENT}\n')
    with Seat([str(binary)], out, scale=OUTPUT_SCALE) as seat:
        seat.wait_for_window("browser")
        wait_for_pixels(seat, "new-tab", (255, 255, 255))
        seat.navigate(url + "/main.html")
        seat.move(920, 510)
        image, marker = wait_for_pixels(seat, "main", MARKERS["main"])
    for label, pixels in measure_chrome(image).items():
        assert_near(f"{label} at {INTERFACE_PERCENT}%", pixels, round(normal[label] * INTERFACE_PERCENT / 100))
    assert_near(f"main page at {INTERFACE_PERCENT}%", marker[2] - marker[0],
                round(100 * TEXT_SCALE * OUTPUT_SCALE))


def capture_replacement(seat, url):
    seat.navigate(url.replace("127.0.0.1", "localhost") + "/main.html")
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
        with Seat([str(args.binary.resolve())], out, scale=OUTPUT_SCALE,
                  env={"RUST_LOG": "browser=debug,warn"}) as seat:
            seat.wait_for_window("browser")
            url = f"http://127.0.0.1:{server.server_port}"
            result = capture(seat, url)
        check_interface_size(out / "interface-size", args.binary.resolve(), url, result["chrome"])
        result["tab_rows"] = {
            label: capture_tab_rows(out / label, args.binary.resolve(), url, pins)
            for label, pins in (("no-pins", 0), ("below-pins", PIN_COUNT))
        }
    (out / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    for label, sample in result["tab_rows"].items():
        print(f"{label}: {sample}", flush=True)
    for label, sample in result["tab_rows"].items():
        for index, pitch in enumerate(sample["pitches"]):
            assert_near(f"{label} rows {index + 1}–{index + 2}", pitch,
                        EXPECTED[TEXT_SCALE]["tab_pitch"], tolerance=0)
        top, bottom = sample["plate"]
        assert_near(f"{label} active tab plate", bottom - top,
                    EXPECTED[TEXT_SCALE]["tab_plate"], tolerance=0)


if __name__ == "__main__":
    main()
