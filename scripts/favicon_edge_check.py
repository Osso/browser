"""Check that website icons have no dark edges on a light background.

Run: python scripts/favicon_edge_check.py OUT_DIR [--binary PATH]
Restores pinned tabs whose icons are discs of one color. Around a disc the file is transparent
and black, as in the icons of most websites. On a light sidebar no pixel of a tile can then be
darker than both the disc and the tile. OUT_DIR must be empty.
"""

import argparse
import hashlib
import io
import json
import time
from pathlib import Path

from PIL import Image, ImageDraw

from layout import FIRST_PINNED_TILE, SECOND_PINNED_TILE, STYLE
from seat import TARGET, Seat

YELLOW = (236, 178, 46)
# Side of the icon file: near the drawn size, and much bigger.
SOURCES = (32, 256)
SCALES = (1.0, 1.5)


def disc(side, color):
    image = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    ImageDraw.Draw(image).ellipse((side // 8, side // 8, side * 7 // 8, side * 7 // 8), (*color, 255))
    data = io.BytesIO()
    image.save(data, "PNG")
    return data.getvalue()


def write_profile(out, scheme, pngs):
    """A profile with one pinned tab for each icon."""
    data = out / "data/browser"
    icons = data / "session-icons"
    icons.mkdir(parents=True)
    tabs = []
    for id, png in enumerate(pngs, 1):
        key = hashlib.sha256(png).hexdigest()
        (icons / f"{key}.png").write_bytes(png)
        tabs.append({"id": id, "panel": "tabs", "pinned": True, "url": f"http://127.0.0.1:9/{id}",
                     "title": f"Icon {id}", "favicon_key": key})
    blank = len(pngs) + 1
    tabs.append({"id": blank, "panel": "tabs", "url": "about:blank", "title": "Blank"})
    window = {"active_panel": "tabs", "active_tab": blank,
              "panels": [{"id": "tabs", "active_tab": blank}], "tabs": tabs}
    (data / "session.json").write_text(json.dumps({"windows": [window]}))
    config = out / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text(f'"sidebar.color_scheme" = "{scheme}"\n')


def icon_at(screen, center, scale):
    """The drawn icon, and the colors of its tile and of its middle."""
    x, y = (round(value * scale) for value in center)
    half = round(STYLE["FAVICON"] * scale / 2)
    icon = screen.crop((x - half, y - half, x + half, y + half)).convert("RGB")
    return icon, icon.getpixel((0, 0)), icon.getpixel((half, half))


def darkest_excess(screen, center, scale):
    """How far the darkest channel of the icon is below both the disc and the tile."""
    icon, tile, middle = icon_at(screen, center, scale)
    assert min(tile) > 200, f"the tile is {tile}"
    assert middle != tile, "the icon is not drawn"
    limits = [min(pair) for pair in zip(tile, middle)]
    pixels = [icon.getpixel((x, y)) for x in range(icon.width) for y in range(icon.height)]
    return max(limit - value for pixel in pixels for limit, value in zip(limits, pixel))


def check(out, binary, scale):
    write_profile(out, "light", [disc(side, YELLOW) for side in SOURCES])
    with Seat([str(binary)], out, scale=scale) as seat:
        seat.wait_for_window("browser")
        time.sleep(3)
        with Image.open(seat.screenshot("icons")) as screen:
            for side, center in zip(SOURCES, (FIRST_PINNED_TILE, SECOND_PINNED_TILE)):
                excess = darkest_excess(screen, center, scale)
                print(f"icon {side} px at scale {scale}: darkest pixel {excess} below", flush=True)
                yield excess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error("OUT_DIR must be empty")
    excesses = [excess for scale in SCALES
                for excess in check(out / f"scale-{scale}", args.binary.resolve(), scale)]
    assert max(excesses) <= 2, f"dark edges: {excesses}"
    print("PASS icons have no dark edges")


if __name__ == "__main__":
    main()
