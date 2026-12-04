"""Verify distinct CSS cursor shapes on a private seat (no real browser profile)."""

import argparse
from pathlib import Path

from layout import ROOT, page_point
from links_check import navigate
from perf import browser_executable
from PIL import Image, ImageChops
from seat import Seat, serve_fixtures
from web_edit_check import wait_for

TARGETS = {"arrow": 90, "hand": 210, "text": 330, "crosshair": 450}
RADIUS = 40


def capture_cursor(seat, name, y):
    x, y = page_point(210, y)
    rect = (x - RADIUS, y - RADIUS, x + RADIUS, y + RADIUS)
    seat.move(x, y)
    background = seat.screenshot(f"{name}-base")
    capture = seat.out / f"{name}-hover.png"
    seat.run("grim", "-c", str(capture))
    with Image.open(background) as base, Image.open(capture) as hover:
        base = base.convert("RGB").crop(rect)
        if base.getextrema() != ((255, 255),) * 3:
            raise AssertionError(f"{name}: target does not have a white background")
        delta = ImageChops.difference(base, hover.convert("RGB").crop(rect))
    if delta.getbbox() is None:
        raise AssertionError(f"{name}: no cursor captured")
    delta.save(seat.out / f"{name}-shape.png")
    return delta.tobytes()


def check_cursors(seat):
    arrow = wait_for(
        lambda: capture_cursor(seat, "arrow", TARGETS["arrow"]), "arrow cursor"
    )
    observed = {arrow}
    for name, y in list(TARGETS.items())[1:]:

        def changed(name=name, y=y):
            shape = capture_cursor(seat, name, y)
            return shape if shape not in observed else None

        observed.add(wait_for(changed, f"distinct {name} cursor"))

    # A change to another shape is not sufficient: leaving a CSS cursor region
    # must restore the exact default cursor, with the same hotspot.
    wait_for(
        lambda: capture_cursor(seat, "return-arrow", TARGETS["arrow"]) == arrow,
        "restored default cursor",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    args = parser.parse_args()
    binary = browser_executable(parser, args.binary)
    args.out.mkdir(parents=True, exist_ok=False)
    home = args.out.resolve() / "home"
    home.mkdir()
    with (
        serve_fixtures() as server,
        Seat([binary], args.out, env={"HOME": str(home)}, scale=1) as seat,
    ):
        seat.wait_for_window("browser")
        navigate(seat, f"http://127.0.0.1:{server.server_port}/cursor.html")
        wait_for(
            lambda: "CROSSHAIR" in seat.text(seat.screenshot("ready")).upper(),
            "CSS cursor fixture",
        )
        check_cursors(seat)
    print("PASS: four distinct CSS cursor shapes and restored default cursor")


if __name__ == "__main__":
    main()
