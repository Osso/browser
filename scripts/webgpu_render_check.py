"""Accept a real WebGPU frame and trusted click in a private browser seat.

    python scripts/webgpu_render_check.py /tmp/webgpu-render [binary]

Uses a local file only. Captures and checks compositor pixels in addition to
reading the fixture's GPU texture readback status. Requires Pillow and tesseract.
"""

import argparse
import time
from pathlib import Path

from layout import ROOT, page_crop, page_point
from perf import browser_executable
from PIL import Image
from seat import Seat, is_unused_tmp_directory

FIXTURE = ROOT / "scripts/fixtures/webgpu-render.html"
CENTER = (148, 100)
RED = (255, 0, 0)
GREEN = (0, 255, 0)


def read_canvas_pixels(image: Path) -> set[tuple[int, int, int]]:
    x, y = CENTER
    region = page_crop(x - 4, y - 4, x + 5, y + 5)
    with Image.open(image) as screen:
        return set(screen.convert("RGB").crop(region).get_flattened_data())


def wait_for_frame(seat, name, expected_status, expected_color, timeout):
    deadline = time.monotonic() + timeout
    while True:
        image = seat.screenshot(name)
        text = seat.text(image)
        pixels = read_canvas_pixels(image)
        failure = next(
            (line for line in text.splitlines() if line.startswith("FAIL ")), None
        )
        if failure:
            raise RuntimeError(
                f"{failure}; compositor RGB {sorted(pixels)}; see {image}"
            )
        if expected_status in text and pixels == {expected_color}:
            print(f"{expected_status}: compositor RGB {expected_color}; {image}")
            return
        if not seat.alive() or time.monotonic() >= deadline:
            raise RuntimeError(
                f"expected {expected_status} and RGB {expected_color}; "
                f"observed {text.strip()!r} and RGB {sorted(pixels)}; see {image}"
            )
        time.sleep(0.25)


def check(out, binary, srgb_view=False):
    with Seat([binary], out, scale=1) as seat:
        seat.wait_for_window("browser")
        seat.key("l", ("ctrl",))
        seat.type(FIXTURE.as_uri() + ("?srgb-view" if srgb_view else ""))
        seat.key("Return")
        red, green = ((137, 0, 0), (0, 137, 0)) if srgb_view else (RED, GREEN)
        wait_for_frame(seat, "before", "READY RED", red, 45)
        seat.click(*page_point(*CENTER))
        seat.move(1200, 670)
        wait_for_frame(seat, "after", "PASS GREEN", green, 15)
    print("PASS: GPU readback and compositor pixels changed after a trusted click")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="new or empty directory below /tmp")
    parser.add_argument(
        "binary", nargs="?", default=str(ROOT / "target/release/browser")
    )
    parser.add_argument(
        "--srgb-view",
        action="store_true",
        help="draw through a declared sRGB view and verify nonlinear color bytes",
    )
    args = parser.parse_args()
    binary = browser_executable(parser, args.binary)
    if not is_unused_tmp_directory(args.out):
        parser.error("output must be a new or empty directory below /tmp")
    check(args.out.resolve(), binary, args.srgb_view)


if __name__ == "__main__":
    main()
