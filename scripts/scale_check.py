"""Render a local page at niri scale 13/12, then close the window.

Checks both imported buffer dimensions against the page area in device pixels,
then confirms that closing the last window exits the app with status 0.

    python scripts/scale_check.py /tmp/browser-scale target/release/browser
"""

import re
import sys
import time
from pathlib import Path

from layout import PAGE_INSET, PAGE_X, PAGE_Y, SCREEN_HEIGHT, SCREEN_WIDTH
from seat import FIXTURES, Seat, seat_processes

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
    seat.wait_for_window("browser")
    seat.key("l", ("ctrl",))
    seat.type((FIXTURES / "history-cedar.html").as_uri())
    seat.key("Return")
    deadline = time.monotonic() + 10
    while "LANDING THREE" not in seat.text(seat.screenshot("scaled-page")).upper():
        if time.monotonic() >= deadline:
            raise AssertionError(
                f"fixture heading did not render; see {out / 'scaled-page.png'}"
            )
        time.sleep(0.2)
    seat.run("niri", "msg", "action", "close-window")
    seat.wait_for_app_exit()
    still_running = app_running(seat, binary)
log = (out / "app.log").read_text(errors="replace")
sizes = [
    tuple(map(int, m))
    for m in re.findall(r"browser::presenter\] imported (\d+)x(\d+)", log)
]
# The page starts after the sidebar and toolbar and ends one frame inset
# from the right and bottom edges. Fractional scaling can round by one pixel.
expected = (
    round(SCREEN_WIDTH - (PAGE_X + PAGE_INSET) * SCALE),
    round(SCREEN_HEIGHT - (PAGE_Y + PAGE_INSET) * SCALE),
)
checks = {
    "buffers imported": bool(sizes),
    "buffers are device pixels": bool(sizes)
    and all(abs(w - expected[0]) <= 1 and abs(h - expected[1]) <= 1 for w, h in sizes),
    "app exits after close-window": not still_running,
    "exit status 0": "app exit status 0" in log,
    "no panic": "panicked" not in log,
}
print("imported sizes:", sorted(set(sizes)), "expected:", expected, "±1 px per axis")
for name, ok in checks.items():
    print("PASS" if ok else "FAIL", name)
sys.exit(0 if all(checks.values()) else 1)
