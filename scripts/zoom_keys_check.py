"""Check physical zoom shortcuts on the active page in a private seat.

Run: python scripts/zoom_keys_check.py OUT [--binary PATH]
Build the browser and scripts/vpointer example first.
"""

import argparse
import json
import time
from pathlib import Path

from PIL import Image, ImageChops

from chrome_scale_check import wait_for_pixels
from layout import TAB_LIST_TOP, TAB_PITCH
from seat import TARGET, Seat, serve_fixtures

MARKERS = {"first": (255, 0, 255), "second": (0, 255, 255)}
MARKER_SIZE = 100


def make_fixtures(directory):
    for name, color in MARKERS.items():
        (directory / f"{name}.html").write_text(
            f"""<!doctype html><meta charset=utf-8><title>{name}</title>
<body style="margin:0;background:white">
<div style="margin:40px;width:{MARKER_SIZE}px;height:24px;background:rgb{color}"></div>
</body>"""
        )


def seed_tabs(out, base_url):
    tabs = [
        {
            "id": index,
            "panel": "tabs",
            "url": f"{base_url}/{name}.html",
            "title": name,
            "pinned": False,
        }
        for index, name in enumerate(("first", "second"), 1)
    ]
    active = 2
    data = out / "data/browser"
    data.mkdir(parents=True)
    (data / "session.json").write_text(
        json.dumps(
            {
                "windows": [
                    {
                        "active_panel": "tabs",
                        "active_tab": active,
                        "tabs": tabs,
                        "panels": [{"id": "tabs", "active_tab": active}],
                    }
                ]
            }
        )
    )


def image_at(seat, name):
    with Image.open(seat.screenshot(name)) as image:
        return image.convert("RGB")


def color_bounds(image, color):
    channels = ImageChops.difference(image, Image.new("RGB", image.size, color)).split()
    different = ImageChops.lighter(ImageChops.lighter(*channels[:2]), channels[2])
    return different.point(lambda value: 255 if value == 0 else 0).getbbox()


def marker_width(seat, name, color, expected=None):
    deadline = time.monotonic() + 5
    width = None
    while time.monotonic() < deadline:
        _, bounds = wait_for_pixels(seat, name, color)
        assert bounds, f"{name} marker is not visible"
        width = bounds[2] - bounds[0]
        if expected is None or width == expected:
            return width, bounds
        time.sleep(0.1)
    return width, bounds


def check_width(label, actual, expected):
    assert abs(actual - expected) <= 1, f"{label}: {actual}px, expected {expected}px"
    print(f"PASS {label}: {actual}px", flush=True)


def check(out, binary):
    out.mkdir(parents=True, exist_ok=True)
    fixtures = out / "fixtures"
    fixtures.mkdir()
    make_fixtures(fixtures)
    with serve_fixtures(fixtures) as server:
        base_url = f"http://127.0.0.1:{server.server_port}"
        seed_tabs(out, base_url)
        with Seat([str(binary)], out, scale=1.0) as seat:
            seat.wait_for_window("browser")
            second_width, _ = marker_width(seat, "second-before", MARKERS["second"])
            toolbar_before = image_at(seat, "toolbar-before").crop(
                (0, 0, 1280, TAB_LIST_TOP)
            )

            seat.click(160, TAB_LIST_TOP + TAB_PITCH // 2)
            width_before, bounds = marker_width(seat, "first-before", MARKERS["first"])
            check_width("active page baseline", width_before, MARKER_SIZE)
            seat.click((bounds[0] + bounds[2]) // 2, (bounds[1] + bounds[3]) // 2)

            seat.key("equal", ("ctrl", "shift"))
            width_shift_plus, _ = marker_width(
                seat, "shift-plus", MARKERS["first"], round(MARKER_SIZE * 1.2)
            )
            check_width(
                "Ctrl+Shift+= active page", width_shift_plus, round(MARKER_SIZE * 1.2)
            )

            seat.key("equal", ("ctrl",))
            width_plus, _ = marker_width(
                seat, "ctrl-equals", MARKERS["first"], round(MARKER_SIZE * 1.2**2)
            )
            check_width("Ctrl+= active page", width_plus, round(MARKER_SIZE * 1.2**2))

            seat.key("minus", ("ctrl",))
            width_minus, _ = marker_width(
                seat, "ctrl-minus", MARKERS["first"], round(MARKER_SIZE * 1.2)
            )
            check_width("Ctrl+- active page", width_minus, round(MARKER_SIZE * 1.2))

            toolbar_after = image_at(seat, "toolbar-after").crop(
                (0, 0, 1280, TAB_LIST_TOP)
            )
            assert (
                ImageChops.difference(toolbar_before, toolbar_after).getbbox() is None
            ), "toolbar pixels changed during page zoom"
            print("PASS toolbar pixels unchanged", flush=True)

            seat.click(160, TAB_LIST_TOP + TAB_PITCH + TAB_PITCH // 2)
            second_after, _ = marker_width(seat, "second-after", MARKERS["second"])
            check_width("other tab remains at baseline", second_after, second_width)

    print("PASS isolated-seat zoom key checks", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    check(args.out.resolve(), args.binary.resolve())


if __name__ == "__main__":
    main()
