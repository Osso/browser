"""Film the sidebar of a private Wayland seat while a tab opens and closes.

Run: python3 -B scripts/row_motion_check.py OUT [--binary PATH] [--case NAME]
The new-tab button follows the last row, so its height shows how the rows move.
Each case keeps its frames as ppm files named by phase and milliseconds.
"""

import argparse
import subprocess
import sys
import threading
import time
from pathlib import Path

from layout import SIDEBAR_WIDTH, TAB_LIST_TOP, TAB_PITCH
from seat import Seat

ROOT = Path(__file__).resolve().parent.parent
REGION = (SIDEBAR_WIDTH, 520)
SECONDS = 1.2
STAGGER = 0.01
CAMERAS = 3


def grab(seat):
    size = f"0,0 {REGION[0]}x{REGION[1]}"
    command = ["grim", "-g", size, "-t", "ppm", "-"]
    return subprocess.run(command, env=seat.env, capture_output=True, check=True).stdout


def button_bottom(frame):
    """The lowest bright pixel in the middle of the sidebar: the foot of the "+"."""
    width, height = REGION
    data = frame[-width * height * 3 :]
    column = width // 2
    for y in reversed(range(height)):
        pixels = data[(y * width + column - 1) * 3 : (y * width + column + 2) * 3]
        if max(pixels) >= 170:
            return y
    raise AssertionError("no new-tab button in the sidebar")


def film(seat, phase, action):
    """Runs the action and returns (seconds, button position, camera) for each frame."""
    frames = []
    start = time.monotonic()

    def record(camera):
        while (at := time.monotonic() - start) < SECONDS:
            frames.append((at, grab(seat), camera))

    cameras = [threading.Thread(target=record, args=(number,)) for number in range(CAMERAS)]
    for camera in cameras:
        camera.start()
        time.sleep(STAGGER)
    action()
    for camera in cameras:
        camera.join()
    frames.sort(key=lambda frame: frame[0])
    for at, frame, camera in frames:
        (seat.out / f"{phase}-{round(at * 1000):04}-{camera}.ppm").write_bytes(frame)
    return [(at, button_bottom(frame), camera) for at, frame, camera in frames]


def describe(track):
    steps = [track[0][:2]]
    for at, y, _ in track[1:]:
        if y != steps[-1][1]:
            steps.append((at, y))
    return " ".join(f"{round(at * 1000)}ms:{y}" for at, y in steps)


def check_track(name, track, rows):
    """Returns how many positions between the first and the last one were seen."""
    positions = [y for _, y, _ in track]
    first, last = positions[0], positions[-1]
    print(f"  {name}: {len(track)} frames, {describe(track)}", flush=True)
    assert abs(last - first - rows * TAB_PITCH) <= 2, f"{name} moved {last - first} px"
    between = {y for y in positions if min(first, last) + 1 < y < max(first, last) - 1}
    # The cameras overlap, so only the frames of one camera have a sure order.
    for camera in range(CAMERAS):
        own = [y for _, y, number in track if number == camera]
        assert own == sorted(own, reverse=rows < 0), f"{name} moves back: {own}"
    return len(between)


def open_and_close(seat, smooth):
    for number in range(3):
        seat.key("t", ("ctrl",))
        time.sleep(1)
    opened = film(seat, "open", lambda: seat.key("t", ("ctrl",)))
    between = check_track("open", opened, 1)
    middle = (SIDEBAR_WIDTH // 2, TAB_LIST_TOP + TAB_PITCH + TAB_PITCH // 2)
    close = film(seat, "close", lambda: seat.click(*middle, button="middle"))
    between += check_track("close a middle tab", close, -1)
    last = film(seat, "close-last", lambda: seat.key("w", ("ctrl",)))
    between += check_track("close the last tab", last, -1)
    # A capture can miss frames of one short motion, so the three count together.
    if smooth:
        assert between >= 6, f"only {between} positions between start and end"
    else:
        assert between == 0, f"{between} positions between start and end"


CASES = {
    "smooth": ("", True),
    "off": ('"sidebar.animations" = false\n', False),
}


def run_case(binary, out, prefs, smooth):
    home, config = out / "home", out / "config/browser"
    home.mkdir(parents=True)
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text(prefs)
    with Seat([binary], out, scale=1, env={"HOME": str(home)}) as seat:
        seat.wait_for_window("browser")
        time.sleep(2)
        try:
            open_and_close(seat, smooth)
        finally:
            seat.screenshot("final")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/browser")
    parser.add_argument("--case", choices=CASES)
    args = parser.parse_args()
    failed = False
    for name, (prefs, smooth) in CASES.items():
        if args.case not in (None, name):
            continue
        try:
            run_case(str(args.binary.resolve()), args.out.resolve() / name, prefs, smooth)
            print(f"PASS {name}", flush=True)
        except (AssertionError, RuntimeError) as error:
            failed = True
            print(f"FAIL {name}: {error}", flush=True)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
