"""Measure frame rate and CPU cost of the copy path in a private seat.

usage: python scripts/perf.py OUT_DIR [--binary PATH] [--seconds N] [--focus X,Y]

Ctrl+L focuses the address field before navigating. --focus clicks a point
instead for comparison with other builds (the GTK version: --focus 600,25).
The probe is served over local HTTP so every build loads the same URL.

Loads the probe page with a requestAnimationFrame animation, so WebKit
renders every frame without input, then samples:
  - the app's own frame log (present: frames/s and ms per commit)
  - CPU time of the browser process and of WebKit's child processes
"""

import argparse
import json
import math
import os
import shutil
import time
from contextlib import contextmanager
from pathlib import Path
from threading import Event

from layout import ROOT
from seat import RangeHandler, Seat, seat_processes, serve_fixtures
CLOCK_TICKS = os.sysconf("SC_CLK_TCK")


def cpu_seconds(pid: int) -> float:
    fields = Path(f"/proc/{pid}/stat").read_bytes().rsplit(b")", 1)[1].split()
    if fields[0] in (b"Z", b"X"):
        raise ProcessLookupError(f"process {pid} has already exited")
    utime, stime = int(fields[11]), int(fields[12])
    return (utime + stime) / CLOCK_TICKS


def process_tree(root: int) -> dict[int, str]:
    """`root` and its descendants, by name."""
    children: dict[int, list[int]] = {}
    names = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_bytes()
        except OSError:
            continue
        pid = int(entry.name)
        prefix, fields = stat.rsplit(b")", 1)
        names[pid] = prefix.split(b"(", 1)[1].decode(errors="replace")
        ppid = int(fields.split()[1])
        children.setdefault(ppid, []).append(pid)
    tree, todo = {}, [root]
    while todo:
        pid = todo.pop()
        tree[pid] = names.get(pid, "?")
        todo.extend(children.get(pid, []))
    return tree


def browser_executable(parser: argparse.ArgumentParser, value: str) -> str:
    executable = shutil.which(value)
    if executable is None:
        parser.error(f"browser executable not found or not executable: {value}")
    return str(Path(executable).resolve())


def find_app(seat: Seat, binary: str) -> int:
    for pid in seat_processes(seat.runtime):
        try:
            if os.readlink(f"/proc/{pid}/exe") == os.path.realpath(binary):
                return pid
        except OSError:
            continue
    raise RuntimeError("browser process not found in the seat")


def read_cpu_sample(app: int, pids) -> dict[int, float]:
    sample = {}
    for pid in pids:
        try:
            sample[pid] = cpu_seconds(pid)
        except (FileNotFoundError, ProcessLookupError) as error:
            if pid == app:
                raise RuntimeError(
                    f"browser process {app} exited during CPU sampling"
                ) from error
    return sample


def sample_cpu(app: int, seconds: float) -> dict[str, float]:
    """CPU use in percent of one core, per process name, over `seconds`."""
    tree = process_tree(app)
    started = time.monotonic()
    before = read_cpu_sample(app, tree)
    time.sleep(seconds)
    after = read_cpu_sample(app, before)
    elapsed = time.monotonic() - started
    usage: dict[str, float] = {}
    for pid, end in after.items():
        name = tree[pid]
        spent = end - before[pid]
        usage[name] = usage.get(name, 0.0) + 100.0 * spent / elapsed
    return {name: round(pct, 1) for name, pct in sorted(usage.items())}


def parse_focus(value: str) -> tuple[int, int]:
    try:
        x, y = value.split(",")
        return int(x), int(y)
    except ValueError as error:
        raise argparse.ArgumentTypeError(
            "expected two integer coordinates: X,Y"
        ) from error


@contextmanager
def animation_fixture():
    ready = Event()

    class Handler(RangeHandler):
        def do_GET(self):
            if self.path != "/perf-ready":
                return super().do_GET()
            self.send_response(204)
            self.end_headers()
            ready.set()

    with serve_fixtures(handler=Handler) as server:
        yield (
            f"http://127.0.0.1:{server.server_port}/input.html?animate&perf",
            ready,
        )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    parser.add_argument("--seconds", type=float, default=15.0)
    parser.add_argument("--focus", type=parse_focus, metavar="X,Y")
    args = parser.parse_args()
    if not math.isfinite(args.seconds) or args.seconds <= 0:
        parser.error("--seconds must be finite and greater than zero")
    binary = browser_executable(parser, args.binary)
    report = args.out / "perf.json"
    report.unlink(missing_ok=True)
    (args.out / "animated.png").unlink(missing_ok=True)
    with (
        animation_fixture() as (animated, ready),
        Seat([binary], args.out, env={"RUST_LOG": "browser=info,warn"}) as seat,
    ):
        time.sleep(4)
        if args.focus:
            seat.click(*args.focus)
        else:
            seat.key("l", ("ctrl",))
        seat.type(animated)
        seat.key("Return")
        if not ready.wait(timeout=10):
            raise RuntimeError(f"animation did not start; see {seat.out / 'app.log'}")
        time.sleep(4)
        app = find_app(seat, binary)
        log_path = args.out / "app.log"
        with log_path.open("rb") as log:
            log.seek(0, os.SEEK_END)
            cpu = sample_cpu(app, args.seconds)
            stages = [
                line
                for line in log.read().decode(errors="replace").splitlines()
                if "browser::stats" in line
            ]
        seat.screenshot("animated")
    result = {
        "binary": args.binary,
        "seconds": args.seconds,
        "cpu_percent_of_one_core": cpu,
        "stage_logs": stages,
    }
    report.write_text(json.dumps(result, indent=2))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
