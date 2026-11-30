"""Screenshots, with the cursor, of the pointer over a link, a text field
and the sidebar. Check by eye: hand, I-beam, arrow.

    python scripts/cursor_check.py /tmp/browser-cursor [binary]
"""

import sys
import time
from pathlib import Path

from seat import Seat

ROOT = Path(__file__).resolve().parent.parent
out = Path(sys.argv[1])
binary = sys.argv[2] if len(sys.argv) > 2 else str(ROOT / "target/release/browser")
with Seat([binary], out, env={"RUST_LOG": "browser=info,warn"}) as seat:
    time.sleep(4)
    seat.key("l", ("ctrl",))
    seat.type((ROOT / "scripts/fixtures/input.html").as_uri())
    seat.key("Return")
    time.sleep(4)
    for name, (x, y) in {"link": (362, 370), "field": (482, 308), "sidebar": (100, 300)}.items():
        seat.move(x, y)
        time.sleep(1)
        seat.run("grim", "-c", str(out / f"{name}-hover.png"))
