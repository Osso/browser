"""Check that the sidebar shows website icons that have the color of its background.

Run: python scripts/favicon_contrast_check.py OUT_DIR [--binary PATH]
Restores two pinned tabs in a dark and in a light sidebar. The first icon is a disc that the
background hides: black or white. It must show. The second is yellow and must keep its color.
Browser draws the icons of these tabs faded, because the tabs are not loaded. OUT_DIR must be empty.
"""

import argparse
import time
from pathlib import Path

from PIL import Image

from favicon_edge_check import YELLOW, disc, icon_at, write_profile
from layout import FIRST_PINNED_TILE, SECOND_PINNED_TILE, style_constants
from seat import TARGET, Seat

HIDDEN = {"dark": (0, 0, 0), "light": (255, 255, 255)}
FADE = style_constants()["UNLOADED_FAVICON_OPACITY"]


def luminance(color):
    channels = [value / 255 for value in color]
    red, green, blue = [value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4
                        for value in channels]
    return 0.2126 * red + 0.7152 * green + 0.0722 * blue


def contrast(one, other):
    dark, light = sorted((luminance(one), luminance(other)))
    return (light + 0.05) / (dark + 0.05)


def check(out, binary, scheme):
    write_profile(out, scheme, [disc(64, HIDDEN[scheme]), disc(64, YELLOW)])
    with Seat([str(binary)], out, scale=1.0) as seat:
        seat.wait_for_window("browser")
        time.sleep(3)
        with Image.open(seat.screenshot("icons")) as screen:
            _, tile, repaired = icon_at(screen, FIRST_PINNED_TILE, 1)
            _, _, kept = icon_at(screen, SECOND_PINNED_TILE, 1)
    ratio = contrast(repaired, tile)
    print(f"{scheme}: {HIDDEN[scheme]} shows as {repaired} on {tile}, contrast {ratio:.2f}", flush=True)
    assert ratio >= 2, "the background hides the icon"
    faded = [round(color * FADE + ground * (1 - FADE)) for color, ground in zip(YELLOW, tile)]
    assert all(abs(one - other) <= 2 for one, other in zip(kept, faded)), f"yellow shows as {kept}, not {faded}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error("OUT_DIR must be empty")
    for scheme in HIDDEN:
        check(out / scheme, args.binary.resolve(), scheme)
    print("PASS the sidebar shows all icons")


if __name__ == "__main__":
    main()
