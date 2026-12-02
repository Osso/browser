"""Screenshots, with the cursor, of the pointer over a link, a text field
and the sidebar. Check by eye: hand, I-beam, arrow.

    python scripts/cursor_check.py /tmp/browser-cursor [binary]
"""

import sys
import time
from pathlib import Path

from layout import ROOT, PROBE_LINK, PROBE_FIELD, SIDEBAR_HOVER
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


out = Path(sys.argv[1])
binary = sys.argv[2] if len(sys.argv) > 2 else str(ROOT / "target/release/browser")
with Seat([binary], out, env={"RUST_LOG": "browser=info,warn"}) as seat:
    time.sleep(4)
    seat.key("l", ("ctrl",))
    seat.type((ROOT / "scripts/fixtures/input.html").as_uri())
    seat.key("Return")
    wait_for_input_page(seat)
    for name, (x, y) in {
        "link": PROBE_LINK,
        "field": PROBE_FIELD,
        "sidebar": SIDEBAR_HOVER,
    }.items():
        seat.move(x, y)
        time.sleep(1)
        seat.run("grim", "-c", str(out / f"{name}-hover.png"))
