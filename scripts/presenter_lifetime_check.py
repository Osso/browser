"""Check DMA-BUF lifetime during animation, resize and tab switches at scale 13/12.

Build the browser, then run: python scripts/presenter_lifetime_check.py OUT BROWSER
"""

import argparse
import os
import re
import time
from collections import Counter
from itertools import pairwise
from pathlib import Path

from seat import Seat, seat_processes, serve_fixtures

CYCLES = 90
MIN_FRAMES = 1_000
MAX_LIVE_BUFFERS = 16  # Two visible-in-turn WebKit buffer pools, including resize overlap.
FD_HEADROOM = 20  # Includes transient files and sockets, not just DMA-BUFs.

CREATED = re.compile(r"zwp_linux_buffer_params_v1#\d+\.created\(new id wl_buffer#(\d+)\)")
DESTROYED = re.compile(r" -> wl_buffer#(\d+)\.destroy\(\)")
ATTACH = re.compile(r" -> wl_surface#(\d+)\.attach\(wl_buffer#(\d+),")
REGISTRY = re.compile(r" -> wl_display#1\.get_registry\(new id wl_registry#\d+\)")
TOPLEVEL_SIZE = re.compile(r"xdg_toplevel#\d+\.configure\(([1-9]\d*), ([1-9]\d*),")
VULKAN_QUERY = re.compile(r"\{mesa (formats|present modes) query\}.*" + REGISTRY.pattern)


def browser_pid(seat: Seat, binary: Path) -> int:
    pid, = (pid for pid in seat_processes(seat.runtime)
            if Path(f"/proc/{pid}/exe").resolve() == binary)
    return pid


def navigate(seat: Seat, url: str):
    seat.key("l", ("ctrl",))
    seat.type(url)
    seat.key("Return")


def churn(seat: Seat, fd_dir: Path) -> list[int]:
    counts = [len(os.listdir(fd_dir))]
    for cycle in range(CYCLES):
        seat.run("niri", "msg", "action", "set-window-width", f"{76 + cycle % 24}%")
        seat.run("niri", "msg", "action", "set-window-height", f"{70 + cycle % 26}%")
        seat.key("Tab", ("ctrl",))
        time.sleep(.75)
        counts.append(len(os.listdir(fd_dir)))
    return counts


def measure_buffers(log: str) -> tuple[int, Counter[str], int]:
    live = set()
    frames = Counter()
    imports = peak = 0
    for line in log.splitlines():
        if match := CREATED.search(line):
            identifier = match[1]
            if identifier in live:
                raise RuntimeError(f"compositor reused live DMA-BUF id {identifier}")
            live.add(identifier)
            imports += 1
            peak = max(peak, len(live))
        elif match := DESTROYED.search(line):
            live.discard(match[1])
        elif (match := ATTACH.search(line)) and match[2] in live:
            frames[match[1]] += 1
    return imports, frames, peak


def both_surfaces_presented_repeatedly(frames: Counter[str]) -> bool:
    return len(frames) == 2 and min(frames.values()) > 1 and frames.total() >= MIN_FRAMES


def exercise(out: Path, binary: Path, url: str) -> tuple[list[int], int, int]:
    app = ["env", "WAYLAND_DEBUG=client", "RUST_LOG=browser=info,warn", str(binary)]
    with Seat(app, out, scale=13 / 12) as seat:
        seat.wait_for_window("browser")
        fd_dir = Path(f"/proc/{browser_pid(seat, binary)}/fd")
        navigate(seat, f"{url}&tab=1")
        time.sleep(3)
        seat.key("t", ("ctrl",))
        navigate(seat, f"{url}&tab=2")
        time.sleep(3)
        log = out / "app.log"
        churn_start = log.stat().st_size
        counts = churn(seat, fd_dir)
        churn_end = log.stat().st_size
        seat.run("niri", "msg", "action", "close-window")
        seat.wait_for_app_exit()
        if fd_dir.is_dir():
            raise RuntimeError("browser did not exit after closing its window")
        return counts, churn_start, churn_end


def measure_churn(startup: str, churn_log: str) -> dict[str, bool]:
    startup_registries = len(REGISTRY.findall(startup))
    churn_registries = len(REGISTRY.findall(churn_log))
    churn_imports = len(CREATED.findall(churn_log))
    configures = TOPLEVEL_SIZE.findall(churn_log)
    resizes = sum(current != previous for previous, current in pairwise(configures))
    print(f"{startup_registries} registry requests at startup, {churn_registries} during "
          f"{resizes} size changes ({CYCLES} churn cycles, {churn_imports} DMA-BUF imports)")
    return {
        "Mesa Vulkan queried formats and present modes at startup": set(
            VULKAN_QUERY.findall(startup)
        )
        == {"formats", "present modes"},
        "DMA-BUF imports during resize and tab churn": churn_imports >= CYCLES,
        "compositor applied size changes": resizes >= CYCLES,
        "no new registries during resize and tab churn": churn_registries == 0,
    }


def first_presenter_error(log):
    return next((line for line in log.splitlines()
                 if "presenter events:" in line or "Failed to render frame:" in line), None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    server = serve_fixtures()
    url = f"http://127.0.0.1:{server.server_address[1]}/input.html?animate"
    try:
        fds, churn_start, churn_end = exercise(args.out.resolve(), args.binary.resolve(), url)
    finally:
        server.shutdown()
        server.server_close()
    transcript = (args.out / "app.log").read_bytes()
    startup = transcript[:churn_start].decode(errors="replace")
    churn_log = transcript[churn_start:churn_end].decode(errors="replace")
    log = transcript.decode(errors="replace")
    imports, frames, peak = measure_buffers(log)
    print(f"attachments by surface: {dict(frames)}; {imports} imports; {peak} live at peak")
    print(f"FD count: {fds[0]} before, {fds[-1]} after, {max(fds)} at peak ({len(fds)} samples)")
    error = first_presenter_error(log)
    if error:
        print(f"First presenter error: {error}")
    checks = {
        "both tab surfaces presented repeatedly": both_surfaces_presented_repeatedly(frames),
        "live DMA-BUFs stayed bounded": peak <= MAX_LIVE_BUFFERS,
        "FD count stayed bounded": max(fds) <= fds[0] + FD_HEADROOM,
        "no presenter or frame errors from startup through close": error is None,
        **measure_churn(startup, churn_log),
    }
    for name, ok in checks.items():
        print(f"{'PASS' if ok else 'FAIL'} {name}")
    return 0 if all(checks.values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
