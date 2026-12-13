"""Check page sharpness on a private 13/12 output with two Niri gap sizes.

Run: BROWSER_SEAT_TEXT_SCALE=1.35 python scripts/page_sharpness_check.py OUT
"""

import argparse
import json
from itertools import pairwise
from pathlib import Path
from unittest.mock import patch

import seat
from chrome_scale_check import OUTPUT_SCALE, wait_for_pixels
from layout import TEXT_SCALE
from page_text_check import MARKER, TEXT, seed_fonts
from PIL import ImageChops

BARS = "".join(
    f'<i style="left:{offset}px"></i><b style="top:{offset}px"></b>'
    for offset in range(0, 960, 8)
)
PAGE = f"""<!doctype html><meta charset=utf-8><title>Page sharpness</title>
<style>
body {{ margin:0; background:white; color:#222; font:13px/1.5 Arial,sans-serif; overflow:hidden }}
div, i, b {{ position:absolute }}
#marker {{ left:4%; top:2%; width:100px; height:12px; background:rgb{MARKER} }}
i {{ top:20%; height:12%; width:3px; background:black }}
b {{ left:4%; width:8%; height:3px; background:black }}
#line {{ top:46%; left:12px; white-space:nowrap; transform:translateZ(0) }}
</style>
<div id="marker"></div>
{BARS}
<div id="line">{TEXT} {TEXT}</div>"""


def measure_bars(line):
    pixels = line.get_flattened_data()
    return {
        "blended": sum(40 <= value <= 215 for value in pixels),
        "sharp": sum(abs(a - b) >= 180 for a, b in pairwise(pixels)),
    }


def text_contrast(image):
    # Compare horizontal changes per unit of ink, not the position of each glyph.
    line = image.crop((500, 340, 1060, 420))
    ink = sum(255 - value for value in line.get_flattened_data())
    assert ink > 100_000, f"Missing or incomplete text: {ink=}"
    edges = ImageChops.difference(line, image.crop((501, 340, 1061, 420)))
    return sum(edges.get_flattened_data()) / ink


def sample(binary, out, url, gap):
    seed_fonts(out)
    config = seat.NIRI_CONFIG.replace("gaps 0", f"gaps {gap}")
    assert f"gaps {gap}" in config, "Missing Niri gap setting"
    with (
        patch.object(seat, "NIRI_CONFIG", config),
        seat.Seat([str(binary)], out, scale=OUTPUT_SCALE) as session,
    ):
        session.wait_for_window("browser")
        session.navigate(url)
        image, _ = wait_for_pixels(session, "sample", MARKER)
    green = image.getchannel("G")
    return {
        "x": measure_bars(green.crop((450, 220, 1180, 221))),
        "y": measure_bars(green.crop((373, 280, 374, 640))),
        "text_contrast": text_contrast(green),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--binary", type=seat.executable_path, default=seat.TARGET / "release/browser"
    )
    args = parser.parse_args()
    if TEXT_SCALE != 1.35:
        parser.error("use BROWSER_SEAT_TEXT_SCALE=1.35")
    out = args.out.resolve()
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        parser.error("OUT must be a new or empty directory")
    files = out / "fixtures"
    files.mkdir(parents=True)
    (files / "index.html").write_text(PAGE)
    with seat.serve_fixtures(files) as server:
        url = f"http://127.0.0.1:{server.server_port}/index.html"
        results = {
            gap: sample(args.binary, out / f"gap-{gap}", url, gap) for gap in (0, 5)
        }
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(results, flush=True)

    # About 125 X and 62 Y transitions. Allow mild vertical antialiasing.
    failures = []
    for gap, row in results.items():
        for axis, expected in (("x", 125), ("y", 62)):
            bars = row[axis]
            if bars["sharp"] < 0.9 * expected or bars["blended"] > 0.1 * expected:
                failures.append(f"gap {gap} {axis} bars: {bars}")
    change = results[5]["text_contrast"] / results[0]["text_contrast"] - 1
    if abs(change) > 0.10:
        failures.append(f"text contrast change: {change:+.1%} (limit ±10%)")
    assert not failures, "; ".join(failures)
    print(f"PASS sharp bars; text contrast change: {change:+.1%}")


if __name__ == "__main__":
    main()
