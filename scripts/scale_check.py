"""Load example.com at niri scale 13/12, then close the window.

Passes when WebKit's buffers are imported at device pixels (wider than the
logical page) and the app exits with status 0 once niri closes its window.

    python scripts/scale_check.py /tmp/browser-scale target/release/browser
"""

import re
import sys
import time
from pathlib import Path

from layout import SCREEN_WIDTH, SIDEBAR_WIDTH
from seat import Seat, seat_processes

SCALE = 13 / 12


def app_running(seat: Seat, binary: str) -> bool:
    for pid in seat_processes(seat.runtime):
        try:
            if Path(f"/proc/{pid}/exe").resolve() == Path(binary).resolve():
                return True
        except OSError:
            continue
    return False


out = Path(sys.argv[1])
binary = sys.argv[2]
with Seat([binary], out, env={"RUST_LOG": "browser=info,warn"}, scale=SCALE) as seat:
    time.sleep(5)
    seat.key("l", ("ctrl",))
    seat.type("example.com")
    seat.key("Return")
    time.sleep(6)
    seat.screenshot("example")
    seat.run("niri", "msg", "action", "close-window")
    time.sleep(3)
    still_running = app_running(seat, binary)
log = (out / "app.log").read_text(errors="replace")
sizes = [tuple(map(int, m)) for m in re.findall(r"browser::presenter\] imported (\d+)x(\d+)", log)]
checks = {
    "buffers imported": bool(sizes),
    # The sidebar occupies logical pixels within the scaled nested output.
    "buffers are device pixels": bool(sizes) and all(
        w > round(SCREEN_WIDTH / SCALE) - SIDEBAR_WIDTH for w, _ in sizes),
    "app exits after close-window": not still_running,
    "exit status 0": "app exit status 0" in log,
    "no panic": "panicked" not in log,
}
print("imported sizes:", sorted(set(sizes)))
for name, ok in checks.items():
    print("PASS" if ok else "FAIL", name)
sys.exit(0 if all(checks.values()) else 1)
