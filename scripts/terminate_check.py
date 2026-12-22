"""Stop Browser the way systemd does: SIGTERM to every process of its unit.

The Agent unit includes Cage, its compositor. The desktop unit does not.
Cage's exit status is that of its child, so a desktop stop also checks Browser's.
"""

import argparse
import os
import signal
import tempfile
import time
from pathlib import Path

from seat import Seat, executable_path, seat_processes
from session_store import read_session

# The deployed unit has no private bus, so its launcher gets no signal here.
HARNESS = {"dbus-run-session", "dbus-run-sessio", "dbus-daemon"}


def saved_tabs(data):
    try:
        return len(read_session(data)["windows"][0]["tabs"])
    except (FileNotFoundError, IndexError):
        return 0


def wait_for_tabs(data, expected):
    deadline = time.monotonic() + 15
    while (count := saved_tabs(data)) != expected:
        if time.monotonic() >= deadline:
            raise AssertionError(f"expected {expected} saved tabs, found {count}")
        time.sleep(0.1)


def unit_processes(runtime, outside):
    """PIDs and names of the processes the unit's control group would hold."""
    named = [
        (pid, Path(f"/proc/{pid}/comm").read_text().strip())
        for pid in seat_processes(runtime)
    ]
    return sorted((pid, name) for pid, name in named if name not in outside)


def check(binary, root, profile):
    data = root / "data" / profile
    outside = HARNESS if profile == "browser-agent" else HARNESS | {"cage"}
    with Seat([str(binary)], root, env={"HOME": str(root)}, renderer="pixman") as seat:
        time.sleep(3)
        seat.key("t", ("ctrl",))
        wait_for_tabs(data, 2)
        processes = unit_processes(seat.runtime, outside)
        seat.key("t", ("ctrl",))
        # Stop inside the 250 ms save delay, so only a clean quit saves this tab.
        time.sleep(0.1)
        before = saved_tabs(data)
        started = time.monotonic()
        for pid, _ in processes:
            os.kill(pid, signal.SIGTERM)
        status = seat.proc.wait(timeout=15)
        elapsed = time.monotonic() - started
    after = saved_tabs(data)
    names = ", ".join(name for _, name in processes)
    result = f"exit {status} after {elapsed:.3f}s; saved tabs {before} -> {after}; signalled {names}"
    if status != 0 or before != 2 or after != 3:
        raise AssertionError(result)
    print(f"PASS {result}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=executable_path)
    parser.add_argument(
        "--profile", choices=("browser-agent", "browser"), default="browser-agent"
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        check(args.binary, Path(directory), args.profile)
