"""Accept a real WebGPU frame and trusted click in a private browser seat.

    python scripts/webgpu_render_check.py /tmp/webgpu-render [binary]
    python scripts/webgpu_render_check.py --scene /tmp/webgpu-scene [binary]

Uses a local file only. Captures and checks compositor pixels in addition to
reading the fixture's GPU texture readback status. --scene draws depth, 4x MSAA,
culling, blending, a cube texture, a compute pass, an image upload and a render
bundle on a premultiplied canvas. Requires Pillow and tesseract.
"""

import argparse
import time
from pathlib import Path

from halcyon import ENGINE_ENV, add_engine_option, engine_command
from layout import ROOT, page_crop, page_point
from perf import browser_executable
from PIL import Image
from seat import Seat, is_unused_tmp_directory

FIXTURE = ROOT / "scripts/fixtures/webgpu-render.html"
SCENE = ROOT / "scripts/fixtures/webgpu-scene.html"
CENTER = (148, 100)
RED = (255, 0, 0)
GREEN = (0, 255, 0)
# Compositor color at a page point in each cell of the scene fixture. The last
# cell is half-transparent blue above the white page.
SCENE_COLORS = {
    (52, 60): GREEN,
    (116, 60): GREEN,
    (180, 60): (128, 128, 128),
    (244, 60): GREEN,
    (52, 140): (0, 0, 255),
    (116, 140): (255, 255, 0),
    (196, 160): GREEN,
    (244, 140): (127, 127, 255),
}


def read_canvas_pixels(
    image: Path, center: tuple[int, int] = CENTER
) -> set[tuple[int, int, int]]:
    x, y = center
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


def check(out, command, srgb_view=False):
    with Seat(command, out, scale=1, env=ENGINE_ENV) as seat:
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


def colors_match(pixels, expected):
    return all(
        abs(value - wanted) <= 2
        for pixel in pixels
        for value, wanted in zip(pixel, expected, strict=True)
    )


def check_scene(out, command):
    with Seat(command, out, scale=1, env=ENGINE_ENV) as seat:
        seat.wait_for_window("browser")
        seat.navigate(SCENE.as_uri())
        deadline = time.monotonic() + 45
        while True:
            image = seat.screenshot("scene")
            text = seat.text(image)
            wrong = {
                point: sorted(pixels)
                for point, expected in SCENE_COLORS.items()
                if not colors_match(pixels := read_canvas_pixels(image, point), expected)
            }
            if "PASS SCENE" in text and not wrong:
                break
            if "FAIL " in text or not seat.alive() or time.monotonic() >= deadline:
                raise RuntimeError(f"observed {text.strip()!r}; wrong {wrong}; see {image}")
            time.sleep(0.25)
    print(f"PASS: GPU readback and compositor pixels of the scene; {image}")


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
    parser.add_argument(
        "--scene", action="store_true", help="draw the scene fixture instead"
    )
    add_engine_option(parser)
    args = parser.parse_args()
    command = engine_command(browser_executable(parser, args.binary), args.engine)
    if not is_unused_tmp_directory(args.out):
        parser.error("output must be a new or empty directory below /tmp")
    if args.scene:
        check_scene(args.out.resolve(), command)
    else:
        check(args.out.resolve(), command, args.srgb_view)


if __name__ == "__main__":
    main()
