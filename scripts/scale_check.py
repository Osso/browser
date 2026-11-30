"""Load example.com at niri scale 13/12, then close the window.

Prints the imported buffer sizes (device pixels) and whether the app exited
cleanly once niri closed its window.
"""

import sys
import time
from pathlib import Path

from seat import Seat, seat_processes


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
with Seat([binary], out, env={"RUST_LOG": "browser=info,warn"}, scale=13 / 12) as seat:
    time.sleep(5)
    seat.type("example.com")
    seat.key("Return")
    time.sleep(6)
    seat.screenshot("example")
    seat.run("niri", "msg", "action", "close-window")
    time.sleep(3)
    print("app running after close-window:", app_running(seat, binary))
log = (out / "app.log").read_text(errors="replace")
print("\n".join(l for l in log.splitlines() if "browser::" in l or "panicked" in l or "app exit status" in l))
