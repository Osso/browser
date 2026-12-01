"""Verify sidebar search with 205,000 synthetic imported visits in a private seat.

From scripts/: python history_search_scale_check.py OUT (CARGO_TARGET_DIR selects the build).
"""

import argparse
import datetime as dt
import json
import os
import tempfile
import time
from pathlib import Path

from history_check import Checks, region
from layout import (
    HISTORY_CLEAR, MARGIN, ROOT, SIDEBAR_SEARCH_REGION, SIDEBAR_SEARCH_RESULTS,
    TAB_LIST_REGION, TAB_PITCH, TOP_HISTORY_BUTTON, TOP_HISTORY_PREF,
)
from search_check import accent_pixels, page_text, press_search, start_browser
from seat import serve_fixtures

VISITS = 205_000
MAX_OBSERVATION_SECONDS = 4


def seed_imported_history(path, base):
    day = dt.datetime.now().astimezone() - dt.timedelta(days=2)
    noon = day.replace(hour=12, minute=0, second=0, microsecond=0)
    start_ms = int(noon.timestamp() * 1000)
    path.parent.mkdir(parents=True)
    with path.open("w") as file:
        for index in range(VISITS):
            timestamp = start_ms + index
            if index == 0:
                slug, title = "oldest", "Archive Oldest"
            elif index == VISITS - 1:
                slug, title = "newest", "Archive Newest"
            else:
                slug, title = f"entry-{index}", f"Archive Visit {index}"
            visit = {"t": timestamp, "t_us": timestamp * 1000 + 17,
                     "url": f"{base}/{slug}.html", "title": title}
            file.write(json.dumps(visit) + "\n")


def timed_check(checks, seat, name, observe, action):
    started = None

    def send_input():
        nonlocal started
        action()
        started = time.monotonic()

    def under_budget(image):
        captured = time.monotonic()
        present, evidence = observe(image)
        elapsed = captured - started
        return present and elapsed < MAX_OBSERVATION_SECONDS, f"frame captured {elapsed:.3f}s after input\n{evidence}"

    checks.check(seat, name, under_budget, action=send_input, timeout=MAX_OBSERVATION_SECONDS)


def check_history_search(checks, seat):
    def collapsed(image):
        sidebar = region(image, TAB_LIST_REGION)
        return str(VISITS) in sidebar and "archive" not in sidebar, sidebar

    timed_check(checks, seat, "History shows the imported day's count without expanding it",
                collapsed, lambda: seat.click(*TOP_HISTORY_BUTTON))

    def all_matched(image):
        if accent_pixels(image, SIDEBAR_SEARCH_RESULTS) < 20:
            return False, "no highlighted results yet"
        bar = region(image, SIDEBAR_SEARCH_REGION, psm=7)
        rows = region(image, SIDEBAR_SEARCH_RESULTS)
        count_visible = str(VISITS) in bar.replace(" ", "")
        return count_visible and "archive newest" in rows, f"{bar}\n{rows}"

    timed_check(checks, seat, "A broad query reports all 205,000 matching visits",
                all_matched, lambda: press_search(seat, "Archive"))

    def earliest_visible(image):
        left, _, right, _ = SIDEBAR_SEARCH_RESULTS
        bottom = HISTORY_CLEAR[1] + MARGIN
        bounds = (left, bottom - 2 * TAB_PITCH, right, bottom)
        border = (right - 10, bounds[1], right - MARGIN, bottom)
        if accent_pixels(image, border) < 10:
            return False, "last row is not selected yet"
        rows = region(image, bounds)
        return "archive oldest" in rows, rows

    timed_check(checks, seat, "Up reaches the bottom result of the virtual history list",
                earliest_visible, lambda: seat.key("Up"))
    checks.check(seat, "Enter opens that oldest visit", page_text("EARLIEST HISTORY VISIT"),
                 action=lambda: seat.key("Return"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    parser.add_argument("--binary", type=Path, default=target / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error("OUT must be empty")
    checks = Checks()
    history = out / "data/browser/history.jsonl"
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True)
    prefs.write_text(TOP_HISTORY_PREF)
    with tempfile.TemporaryDirectory(prefix="browser-history-search-fixtures-") as directory:
        root = Path(directory)
        (root / "oldest.html").write_text("<title>Earliest</title><h1>EARLIEST HISTORY VISIT</h1>")
        server = serve_fixtures(root)
        base = f"http://127.0.0.1:{server.server_address[1]}"
        try:
            seed_imported_history(history, base)
            with start_browser(args.binary.resolve(), out) as seat:
                seat.wait_for_window("browser")
                check_history_search(checks, seat)
        finally:
            server.shutdown()
            server.server_close()
            if history.exists():
                history.unlink()
            (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    return not checks.results or not all(row["ok"] for row in checks.results)


if __name__ == "__main__":
    raise SystemExit(main())
