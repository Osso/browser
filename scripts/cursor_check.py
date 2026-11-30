"""Screenshots, with the cursor, of the pointer over a link, a text field
and the sidebar. Check by eye: hand, I-beam, arrow.

    python scripts/cursor_check.py /tmp/browser-cursor [binary]
"""

import sys
import time
from pathlib import Path

from layout import ROOT, PROBE_LINK, PROBE_FIELD, SIDEBAR_HOVER
from seat import Seat
out = Path(sys.argv[1])
binary = sys.argv[2] if len(sys.argv) > 2 else str(ROOT / "target/release/browser")
with Seat([binary], out, env={"RUST_LOG": "browser=info,warn"}) as seat:
    time.sleep(4)
    seat.key("l", ("ctrl",))
    seat.type((ROOT / "scripts/fixtures/input.html").as_uri())
    seat.key("Return")
    time.sleep(4)
    for name, (x, y) in {"link": PROBE_LINK, "field": PROBE_FIELD, "sidebar": SIDEBAR_HOVER}.items():
        seat.move(x, y)
        time.sleep(1)
        seat.run("grim", "-c", str(out / f"{name}-hover.png"))
