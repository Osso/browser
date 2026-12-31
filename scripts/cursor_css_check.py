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


def capture_cursor(seat, name, y, *, move=True):
    x, y = page_point(210, y)
    rect = (x - RADIUS, y - RADIUS, x + RADIUS, y + RADIUS)
    if move:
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
    observed = {"arrow": arrow}
    for name, y in list(TARGETS.items())[1:]:

        def changed(name=name, y=y):
            shape = capture_cursor(seat, name, y)
            return shape if shape not in observed.values() else None

        observed[name] = wait_for(changed, f"distinct {name} cursor")

    # A change to another shape is not sufficient: leaving a CSS cursor region
    # must restore the exact default cursor, with the same hotspot.
    wait_for(
        lambda: capture_cursor(seat, "return-arrow", TARGETS["arrow"]) == arrow,
        "restored default cursor",
    )
    return observed


def check_tab_cursors(seat, url, observed):
    seat.key("t", ("ctrl",))
    navigate(seat, f"{url}#hand")
    wait_for(
        lambda: "ALTERNATE" in seat.text(seat.screenshot("alternate-page")).upper(),
        "alternate tab visible",
    )
    y = TARGETS["hand"]
    wait_for(
        lambda: capture_cursor(seat, "alternate-crosshair", y) == observed["crosshair"],
        "alternate tab crosshair",
    )
    seat.key("Tab", ("ctrl", "shift"))
    wait_for(
        lambda: "POINTER" in seat.text(seat.screenshot("original-page")).upper(),
        "original tab visible",
    )
    wait_for(
        lambda: (
            capture_cursor(seat, "original-hand", y, move=False) == observed["hand"]
        ),
        "original tab hand without moving pointer",
    )
    seat.key("Tab", ("ctrl",))
    wait_for(
        lambda: "ALTERNATE" in seat.text(seat.screenshot("alternate-return")).upper(),
        "alternate tab visible again",
    )
    wait_for(
        lambda: (
            capture_cursor(seat, "alternate-return-crosshair", y, move=False)
            == observed["crosshair"]
        ),
        "alternate tab crosshair without moving pointer",
    )


def check_moved_cursor(seat, hand):
    from layout import FIRST_TAB_ROW, PAGE_MIDDLE

    # The first tab last reported a hand. Moving it must not require a new shape change.
    seat.drag(FIRST_TAB_ROW, PAGE_MIDDLE, steps=40)
    wait_for(lambda: len(seat.window_ids("browser")) == 2, "second window")
    wait_for(
        lambda: "POINTER" in seat.text(seat.screenshot("moved-page")).upper(),
        "moved cursor fixture",
    )
    wait_for(
        lambda: capture_cursor(seat, "moved-hand", TARGETS["hand"]) == hand,
        "hand on the moved tab",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    parser.add_argument("--osso", action="store_true", help="run the original tab in Osso")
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
        url = f"http://127.0.0.1:{server.server_port}/cursor.html"
        navigate(seat, url)
        wait_for(
            lambda: "CROSSHAIR" in seat.text(seat.screenshot("ready")).upper(),
            "CSS cursor fixture",
        )
        if args.osso:
            from osso_engine_check import reopen_first_in_osso

            reopen_first_in_osso(seat)
            wait_for(
                lambda: "CROSSHAIR" in seat.text(seat.screenshot("osso-ready")).upper(),
                "Osso cursor fixture",
            )
        observed = check_cursors(seat)
        check_tab_cursors(seat, url, observed)
        if args.osso:
            check_moved_cursor(seat, observed["hand"])
            print("PASS: moved Osso tab hand")
    print(
        "PASS: four distinct CSS cursor shapes, restored default cursor and tab switching"
    )


if __name__ == "__main__":
    main()
