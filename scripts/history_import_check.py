"""Check Firefox history import against the browser in a private headless seat.

Usage (from scripts/): python history_import_check.py OUT_DIR
Build first: cargo build --bin browser --example vpointer --example import_history
"""

import argparse
import json
import os
import re
import sqlite3
import subprocess
from contextlib import closing
from pathlib import Path

from history_check import Checks, click_word, history_path, region
from layout import HISTORY_ROWS, TOP_HISTORY_BUTTON, TOP_HISTORY_PREF
from seat import TARGET, Seat

APRIL = "sun 21 apr 2024"
MARCH = "tue 19 mar 2024"
FIXTURE_MARKERS = re.compile(
    "|".join(
        map(
            re.escape,
            (
                APRIL,
                MARCH,
                "atlas notes",
                "birch grove",
                "cedar meadow",
                "hidden download",
            ),
        )
    )
)


def create_places(path):
    with closing(sqlite3.connect(path)) as database:
        database.executescript("""
            CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT);
            CREATE TABLE moz_historyvisits (id INTEGER PRIMARY KEY, place_id INTEGER,
                visit_date INTEGER, visit_type INTEGER);
            INSERT INTO moz_places VALUES
                (1, 'https://atlas.example', 'Atlas Notes'),
                (2, 'http://birch.example', 'Birch Grove'),
                (3, 'https://cedar.example', 'Cedar Meadow'),
                (4, 'https://hidden.example', 'Hidden Download');
            INSERT INTO moz_historyvisits VALUES
                (1, 1, unixepoch('2024-04-21 13:15:00') * 1000000 + 123, 2),
                (2, 2, unixepoch('2024-04-21 11:45:00') * 1000000 + 456, 1),
                (3, 3, unixepoch('2024-03-19 08:30:00') * 1000000 + 789, 1),
                (4, 4, unixepoch('2024-03-19 14:00:00') * 1000000, 7);
        """)


def run_import(importer, source, env, log):
    result = subprocess.run(
        [str(importer), str(source)], check=False, env=env, capture_output=True, text=True, timeout=20,
    )
    log.write_text(result.stdout + result.stderr)
    return result


def ordered_text(*markers):
    def observe(image):
        text = region(image, HISTORY_ROWS)
        return FIXTURE_MARKERS.findall(text) == list(markers), text
    return observe


def check_locked(out, importer, source, env):
    before = history_path(out).read_bytes()
    refused = run_import(importer, source, env, out / "refusal.log")
    unchanged = history_path(out).read_bytes() == before
    message = "close the browser" in refused.stderr
    return refused.returncode != 0 and message and unchanged, refused.stderr


def check_panel(checks, seat):
    image = checks.check(seat, "imported visits show two day headers in order",
                         ordered_text(APRIL, MARCH), action=lambda: seat.click(*TOP_HISTORY_BUTTON))
    image = checks.check(seat, "April lists its two imported titles newest first",
                         ordered_text(APRIL, "atlas notes", "birch grove", MARCH),
                         action=lambda: click_word(seat, image, HISTORY_ROWS, "Apr"))
    checks.check(seat, "March lists its imported title under March only",
                 ordered_text(APRIL, "atlas notes", "birch grove", MARCH, "cedar meadow"),
                 action=lambda: click_word(seat, image, HISTORY_ROWS, "Mar"))


def executable_path(value):
    path = Path(value).resolve()
    if not path.is_file() or not os.access(path, os.X_OK):
        raise argparse.ArgumentTypeError(f"not an executable file: {path}")
    return path


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=executable_path, default=str(TARGET / "debug/browser"))
    parser.add_argument("--importer", type=executable_path, default=str(TARGET / "debug/examples/import_history"))
    args = parser.parse_args()
    out = args.out.resolve()
    if (out / "data").exists() or (out / "config").exists() or (out / "places.sqlite").exists():
        parser.error("OUT_DIR must have no existing browser profile or Places fixture")
    out.mkdir(parents=True, exist_ok=True)
    source = out / "places.sqlite"
    create_places(source)
    env = dict(os.environ, XDG_DATA_HOME=str(out / "data"), TZ="UTC")
    run_import(args.importer, source, env, out / "import.log").check_returncode()
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True)
    prefs.write_text(TOP_HISTORY_PREF)
    checks = Checks()
    try:
        with Seat([str(args.binary)], out, scale=1.0, env={"TZ": "UTC"}) as seat:
            seat.wait_for_window("browser")
            checks.check(seat, "import refuses to replace a running browser profile",
                         lambda _: check_locked(out, args.importer, source, env), timeout=0)
            check_panel(checks, seat)
    finally:
        (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    passed = sum(row["ok"] for row in checks.results)
    print(f"{passed}/{len(checks.results)} passed")
    raise SystemExit(0 if passed == len(checks.results) else 1)


if __name__ == "__main__":
    main()
