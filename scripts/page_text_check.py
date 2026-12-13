"""Compare opaque and transparent composited text on a private 13/12 output.

Run: python scripts/page_text_check.py OUT --binary target/release/browser
"""

import argparse
import json
import os
import subprocess
from pathlib import Path

from chrome_scale_check import OUTPUT_SCALE, wait_for_pixels
from layout import TEXT_SCALE
from seat import TARGET, Seat, executable_path, serve_fixtures

MARKER = (255, 0, 255)
# Each row starts at the same physical pixel phase: 48 CSS px = 52 output px.
PITCH = 48
TEXT = " ".join(["Green hills and blue skies."] * 4)
PAGE = f"""<!doctype html><meta charset=utf-8><title>Page text</title>
<style>
body {{ margin:0; background:white; font:13px/1.5 Arial,sans-serif; color:#222 }}
div {{ margin-left:48px; height:{PITCH}px; white-space:nowrap }}
#marker {{ margin-top:48px; width:120px; background:rgb{MARKER} }}
#layer {{ transform:translateZ(0) }}
</style>
<div id="marker"></div>
<div>{TEXT}</div>
<div id="layer">{TEXT}</div>"""


def seed_fonts(out):
    env = {
        **os.environ,
        "XDG_CONFIG_HOME": str(out / "config"),
        "GSETTINGS_BACKEND": "keyfile",
    }
    settings = {
        "font-antialiasing": "rgba",
        "font-hinting": "slight",
        "font-rgba-order": "rgb",
    }
    for key, value in settings.items():
        subprocess.run(
            ["gsettings", "set", "org.gnome.desktop.interface", key, value],
            env=env,
            check=True,
        )


def measure_row(image, left, top):
    # Skip the marker's antialiased bottom edge above the first line.
    pixels = image.crop((left, top + 2, left + 800, top + 32)).get_flattened_data()
    return {
        "green_ink": sum(255 - g for _, g, _ in pixels),
        "dark_pixels": sum(g < 160 for _, g, _ in pixels),
        "lcd_pixels": sum(abs(r - b) >= 10 for r, _, b in pixels),
    }


def check(seat, url):
    seat.wait_for_window("browser")
    seat.navigate(url)
    image, (left, top, _, bottom) = wait_for_pixels(seat, "page-text", MARKER)
    pitch = round(PITCH * OUTPUT_SCALE)
    assert abs(bottom - top - pitch) <= 1, f"Unexpected marker height: {bottom - top}px"
    rows = {
        "opaque": measure_row(image, left, bottom),
        "transparent": measure_row(image, left, bottom + pitch),
    }
    (seat.out / "results.json").write_text(json.dumps(rows, indent=2) + "\n")
    print(rows, flush=True)
    for name, row in rows.items():
        assert row["dark_pixels"] > 500, f"Missing or incomplete {name} text: {row}"
    opaque = rows["opaque"]
    assert opaque["lcd_pixels"] > 100, f"Missing opaque LCD fringes: {opaque}"
    excess = rows["transparent"]["green_ink"] / opaque["green_ink"] - 1
    assert abs(excess) <= 0.10, (
        f"Transparent vs opaque green ink: {excess:+.1%} (limit ±10%)"
    )
    print(f"PASS transparent vs opaque green ink: {excess:+.1%}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--binary", type=executable_path, default=TARGET / "release/browser"
    )
    args = parser.parse_args()
    if TEXT_SCALE != 1.0:
        parser.error("use BROWSER_SEAT_TEXT_SCALE=1.0")
    out = args.out.resolve()
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        parser.error("OUT must be a new or empty directory")
    files = out / "fixtures"
    files.mkdir(parents=True)
    (files / "text.html").write_text(PAGE)
    seed_fonts(out)
    with (
        serve_fixtures(files) as server,
        Seat([str(args.binary)], out, scale=OUTPUT_SCALE) as seat,
    ):
        check(seat, f"http://127.0.0.1:{server.server_port}/text.html")


if __name__ == "__main__":
    main()
