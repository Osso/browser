"""Compare full and agent builds on fresh blank tabs in private Cage seats.

usage: python scripts/build_comparison.py OUT_DIR --full <binary> --agent <binary>

Each run launches one binary directly in cage (no nested compositor, no
scale, no CLI, no page load, fresh profile per run under OUT_DIR) and
measures:
  - launch to first visible (non-uniform) frame; a wrapper stamps monotonic
    time immediately before exec'ing the binary, as in session_check
  - idle PSS summed across the browser process tree (smaps_rollup Pss)
  - idle CPU summed across the same tree, percent of one core
Runs interleave full/agent (3 each), starting order alternating per round.
Writes OUT_DIR/comparison.json with medians and raw per-run values.
"""

import argparse
import json
import sys
import time
from pathlib import Path
from statistics import median

from PIL import Image

from perf import browser_executable, find_app, process_tree, sample_cpu
from seat import Seat

RUNS = 3
FIRST_FRAME_TIMEOUT_S = 15.0
SETTLE_S = 2.0
IDLE_S = 5.0
START_MARKER = "build-comparison start "
START_WRAPPER = (
    "import os, sys, time; "
    f"print({START_MARKER!r} + str(time.monotonic_ns()), flush=True); "
    "os.execv(sys.argv[1], sys.argv[1:])"
)


def wait_launch_stamp(log: Path, seat: Seat) -> int:
    deadline = time.monotonic() + FIRST_FRAME_TIMEOUT_S
    while time.monotonic() < deadline:
        if not seat.alive():
            raise RuntimeError(f"cage exited before launch stamp; see {log}")
        try:
            lines = log.read_text(errors="replace").splitlines()
        except FileNotFoundError:
            lines = []
        for line in lines:
            if line.startswith(START_MARKER):
                return int(line.removeprefix(START_MARKER))
        time.sleep(0.005)
    raise TimeoutError(f"no launch stamp within {FIRST_FRAME_TIMEOUT_S}s; see {log}")


def wait_first_frame(seat: Seat, started_ns: int) -> float:
    deadline = time.monotonic() + FIRST_FRAME_TIMEOUT_S
    while time.monotonic() < deadline:
        if not seat.alive():
            raise RuntimeError(
                f"browser exited before first frame; see {seat.out / 'app.log'}"
            )
        with Image.open(seat.screenshot("first-frame")) as frame:
            extrema = frame.getextrema()
        if not all(low == high for low, high in extrema):
            return (time.monotonic_ns() - started_ns) / 1e9
        time.sleep(0.01)
    raise TimeoutError(
        f"no visible first frame within {FIRST_FRAME_TIMEOUT_S}s; see {seat.out / 'app.log'}"
    )


def tree_pss_bytes(root: int) -> int:
    total_kib = 0
    for pid in process_tree(root):
        try:
            lines = Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()
        except FileNotFoundError as error:
            if pid == root:
                raise RuntimeError(
                    f"browser process {root} exited during PSS sampling"
                ) from error
            continue
        total_kib += sum(
            int(line.split()[1]) for line in lines if line.startswith("Pss:")
        )
    return total_kib * 1024


def measure(binary: str, out: Path) -> dict:
    if out.exists():
        raise FileExistsError(f"fresh run directory required: {out}")
    app = [sys.executable, "-c", START_WRAPPER, str(binary)]
    with Seat(app, out) as seat:
        launch_s = wait_first_frame(seat, wait_launch_stamp(seat.out / "app.log", seat))
        time.sleep(SETTLE_S)
        pid = find_app(seat, str(binary))
        return {
            "launch_to_first_frame_s": round(launch_s, 3),
            "idle_pss_bytes": tree_pss_bytes(pid),
            "idle_cpu_percent_of_one_core": round(
                sum(sample_cpu(pid, IDLE_S).values()), 1
            ),
        }


def summarize(values: list) -> dict:
    return {"median": median(values), "raw": values}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--full", required=True)
    parser.add_argument("--agent", required=True)
    args = parser.parse_args()
    binaries = {
        "full": browser_executable(parser, args.full),
        "agent": browser_executable(parser, args.agent),
    }
    if binaries["full"] == binaries["agent"]:
        parser.error("--full and --agent must be different binaries")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    raw = {label: [] for label in binaries}
    order = []
    for index in range(RUNS):
        for label in ("full", "agent") if index % 2 == 0 else ("agent", "full"):
            order.append(label)
            result = measure(binaries[label], out / f"{label}-{index}")
            raw[label].append(result)
            print(f"{label} run {index}: {result}", flush=True)
    variants = {
        label: {
            "binary": binaries[label],
            **{key: summarize([row[key] for row in rows]) for key in rows[0]},
        }
        for label, rows in raw.items()
    }
    result = {
        "runs_per_variant": RUNS,
        "order": order,
        "conditions": {
            "seat": "cage headless direct, no nested compositor or scale",
            "profile": "fresh per run",
            "page": "blank tab, no navigation",
            "settle_s": SETTLE_S,
            "idle_cpu_s": IDLE_S,
        },
        "variants": variants,
    }
    report = out / "comparison.json"
    report.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
