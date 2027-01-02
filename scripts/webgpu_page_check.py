"""Measure a WebGPU page in a private browser seat.

    python scripts/webgpu_page_check.py URL /tmp/webgpu-page [binary]

Loads the page, drags across it, and samples CPU time and memory of the page's
web process and of the GPU process. Writes load.png, dragged.png, end.png and
samples.json. Fails when the drag does not change the picture or a console line
reports a WebGPU error. Console lines need an engine with probe-console.patch.
"""

import argparse
import json
import os
import re
import time
from pathlib import Path

from layout import ROOT, page_point
from perf import browser_executable
from PIL import Image, ImageChops
from seat import Seat, is_unused_tmp_directory, seat_processes

ENGINE_PREFIX = Path.home() / ".local/libexec/browser/halcyon"
TICKS = os.sysconf("SC_CLK_TCK")
WEBGPU_ERROR = re.compile(r"CONSOLE.*(error|warn).*(GPU|shader|pipeline)", re.I)


def process_sample(pid):
    """Return (name, CPU seconds, resident + swapped MiB), or None after exit."""
    try:
        status = Path(f"/proc/{pid}/status").read_text()
        fields = Path(f"/proc/{pid}/stat").read_text().rpartition(")")[2].split()
    except (FileNotFoundError, ProcessLookupError):
        return None
    sizes = re.findall(r"^Vm(?:RSS|Swap):\s+(\d+)", status, re.M)
    name = re.search(r"^Name:\t(.*)", status, re.M)[1]
    return name, (int(fields[11]) + int(fields[12])) / TICKS, sum(map(int, sizes)) // 1024


def sample_processes(runtime):
    samples = {}
    for pid in seat_processes(runtime):
        sample = process_sample(pid)
        if sample and sample[0] in ("WPEWebProcess", "WPEGPUProcess"):
            samples[pid] = sample
    return samples


def measure(seat, seconds, interval):
    started = time.monotonic()
    rows = []
    while True:
        rows.append((time.monotonic() - started, sample_processes(seat.runtime)))
        if rows[-1][0] >= seconds or not seat.alive():
            return rows
        time.sleep(interval)


def summarize(rows):
    """Average CPU and memory course of each process that lived to the end."""
    summary = []
    (start, first), (end, last) = rows[0], rows[-1]
    for pid, (name, cpu, _) in last.items():
        if pid not in first:
            continue
        memory = [samples[pid][2] for _, samples in rows if pid in samples]
        summary.append(
            {
                "pid": pid,
                "name": name,
                "cpu_percent": round(100 * (cpu - first[pid][1]) / (end - start), 1),
                "memory_mib": memory[:: max(1, len(memory) // 12)] + [memory[-1]],
                "peak_mib": max(memory),
            }
        )
    return summary


def page_changed(before, after):
    with Image.open(before) as a, Image.open(after) as b:
        return ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox()


def check(args, command):
    env = {"LD_LIBRARY_PATH": str(ENGINE_PREFIX / "lib")}
    with Seat(command, args.out, scale=1, env=env) as seat:
        seat.wait_for_window("browser")
        seat.navigate(args.url)
        time.sleep(args.load)
        loaded = seat.screenshot("load")
        seat.drag(page_point(300, 300), page_point(700, 380), steps=30)
        time.sleep(2)
        dragged = seat.screenshot("dragged")
        rows = measure(seat, args.minutes * 60, args.interval)
        seat.screenshot("end")
        alive = seat.alive()
    (args.out / "samples.json").write_text(json.dumps(rows))
    for process in summarize(rows):
        print(json.dumps(process))
    log = (args.out / "app.log").read_text(errors="replace")
    errors = list(dict.fromkeys(filter(WEBGPU_ERROR.search, log.splitlines())))
    for line in errors[:20]:
        print("CONSOLE", line[:400])
    if not alive:
        raise SystemExit("FAIL: the browser ended")
    if not page_changed(loaded, dragged):
        raise SystemExit("FAIL: the drag did not change the picture")
    if errors:
        raise SystemExit(f"FAIL: {len(errors)} different WebGPU console errors")
    print(f"PASS: the picture changed after the drag; pictures in {args.out}")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("url")
    parser.add_argument("out", type=Path, help="new or empty directory below /tmp")
    parser.add_argument(
        "binary", nargs="?", default=str(ROOT / "target/release/browser")
    )
    parser.add_argument("--minutes", type=float, default=1, help="time to sample")
    parser.add_argument("--interval", type=float, default=5, help="seconds per sample")
    parser.add_argument("--load", type=float, default=20, help="seconds to load")
    parser.add_argument(
        "--engine",
        type=Path,
        help=f"engine image to show to the browser at {ENGINE_PREFIX}",
    )
    args = parser.parse_args()
    command = [browser_executable(parser, args.binary)]
    if not is_unused_tmp_directory(args.out):
        parser.error("output must be a new or empty directory below /tmp")
    args.out = args.out.resolve()
    if args.engine:
        bind = ["--dev-bind", "/", "/", "--bind", args.engine.resolve(), ENGINE_PREFIX]
        command = ["bwrap", *map(str, bind), "--", *command]
    check(args, command)


if __name__ == "__main__":
    main()
