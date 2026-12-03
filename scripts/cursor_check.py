"""Screenshots, with the cursor, of the pointer over a link, a text field
and the sidebar. Check by eye: hand, I-beam, arrow.

    python scripts/cursor_check.py /tmp/browser-cursor [binary]
"""

import argparse
import time
from pathlib import Path

from layout import ROOT, PROBE_LINK, PROBE_FIELD, SIDEBAR_HOVER
from perf import browser_executable
from seat import Seat


def wait_for_input_page(seat):
    deadline = time.monotonic() + 8
    while True:
        image = seat.screenshot("input-page")
        if "LINKTARGET" in seat.text(image).upper():
            return
        if time.monotonic() >= deadline:
            raise RuntimeError(f"input fixture link did not appear; see {image}")
        time.sleep(0.2)


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("out", type=Path, help="directory for the cursor screenshots")
parser.add_argument(
    "binary",
    nargs="?",
    default=str(ROOT / "target/release/browser"),
    help="browser executable (default: target/release/browser)",
)
args = parser.parse_args()
out = args.out
binary = browser_executable(parser, args.binary)
hover_targets = {
    out / "link-hover.png": PROBE_LINK,
    out / "field-hover.png": PROBE_FIELD,
    out / "sidebar-hover.png": SIDEBAR_HOVER,
}
for screenshot in hover_targets:
    screenshot.unlink(missing_ok=True)
with Seat([binary], out, env={"RUST_LOG": "browser=info,warn"}) as seat:
    time.sleep(4)
    seat.key("l", ("ctrl",))
    seat.type((ROOT / "scripts/fixtures/input.html").as_uri())
    seat.key("Return")
    wait_for_input_page(seat)
    for screenshot, (x, y) in hover_targets.items():
        seat.move(x, y)
        time.sleep(1)
        seat.run("grim", "-c", str(screenshot))
