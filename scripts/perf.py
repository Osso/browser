"""Measure frame rate and CPU cost of the copy path in a private seat.

usage: python scripts/perf.py OUT_DIR [--binary PATH] [--seconds N] [--focus X,Y]

--focus clicks a point before typing the URL, for builds whose URL bar is
not focused at start (the GTK version: --focus 600,25). The probe is served
over local HTTP so every build loads the same URL.

Loads the probe page with a requestAnimationFrame animation, so WebKit
renders every frame without input, then samples:
  - the app's own frame log (present: frames/s and ms per commit)
  - CPU time of the browser process and of WebKit's child processes
"""

import argparse
import functools
import http.server
import json
import threading
import os
import re
import time
from pathlib import Path

from seat import Seat

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "scripts/fixtures"
CLOCK_TICKS = os.sysconf("SC_CLK_TCK")


def cpu_seconds(pid: int) -> float:
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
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
            stat = (entry / "stat").read_text()
        except OSError:
            continue
        pid = int(entry.name)
        names[pid] = stat[stat.index("(") + 1 : stat.rindex(")")]
        ppid = int(stat.rsplit(")", 1)[1].split()[1])
        children.setdefault(ppid, []).append(pid)
    tree, todo = {}, [root]
    while todo:
        pid = todo.pop()
        tree[pid] = names.get(pid, "?")
        todo.extend(children.get(pid, []))
    return tree


def find_app(seat: Seat, binary: str) -> int:
    for pid in process_tree(seat.proc.pid):
        try:
            if os.readlink(f"/proc/{pid}/exe") == os.path.realpath(binary):
                return pid
        except OSError:
            continue
    raise RuntimeError("browser process not found in the seat")


def sample_cpu(app: int, seconds: float) -> dict[str, float]:
    """CPU use in percent of one core, per process name, over `seconds`."""
    tree = process_tree(app)
    before = {pid: cpu_seconds(pid) for pid in tree}
    time.sleep(seconds)
    usage: dict[str, float] = {}
    for pid, name in tree.items():
        try:
            spent = cpu_seconds(pid) - before[pid]
        except OSError:
            continue
        usage[name] = usage.get(name, 0.0) + 100.0 * spent / seconds
    return {name: round(pct, 1) for name, pct in sorted(usage.items())}


def stage_lines(log: str, since: int) -> list[str]:
    return [l for l in log[since:].splitlines() if "browser::stats" in l]


def serve_fixtures() -> http.server.ThreadingHTTPServer:
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(FIXTURES))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", default=str(ROOT / "target/release/browser"))
    parser.add_argument("--seconds", type=float, default=15.0)
    parser.add_argument("--focus", type=lambda v: tuple(map(int, v.split(","))))
    args = parser.parse_args()
    server = serve_fixtures()
    animated = f"http://127.0.0.1:{server.server_address[1]}/input.html?animate"
    with Seat([args.binary], args.out, env={"RUST_LOG": "browser=info,warn"}) as seat:
        time.sleep(4)
        if args.focus:
            seat.click(*args.focus)
        seat.type(animated)
        seat.key("Return")
        time.sleep(4)
        app = find_app(seat, args.binary)
        log_path = args.out / "app.log"
        mark = len(log_path.read_text(errors="replace"))
        cpu = sample_cpu(app, args.seconds)
        seat.screenshot("animated")
        stages = stage_lines(log_path.read_text(errors="replace"), mark)
    server.shutdown()
    result = {"binary": args.binary, "seconds": args.seconds, "cpu_percent_of_one_core": cpu, "stage_logs": stages}
    (args.out / "perf.json").write_text(json.dumps(result, indent=2))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
