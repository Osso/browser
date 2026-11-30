"""Load example.com at niri scale 13/12 and record frame sizes."""
import sys, time
from pathlib import Path
from seat import Seat

out = Path(sys.argv[1])
binary = sys.argv[2]
with Seat([binary], out, env={"RUST_LOG": "browser=info,warn"}, scale=13 / 12) as seat:
    time.sleep(5)
    seat.type("example.com")
    seat.key("Return")
    time.sleep(6)
    seat.screenshot("example")
log = (out / "app.log").read_text(errors="replace")
print("\n".join(l for l in log.splitlines() if "browser::page" in l))
