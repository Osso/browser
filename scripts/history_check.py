"""Check persistent browsing history using a private headless seat.

Usage: python scripts/history_check.py OUT_DIR [--binary PATH]
Build first: cargo build --release --bins; cargo build --bins --examples
Use a fresh OUT_DIR; the first and second seats deliberately share its profile.
"""

import argparse
from datetime import datetime
import io
import json
from pathlib import Path
import re
import time

from PIL import Image, ImageOps

from layout import (
    HISTORY_SIDEBAR as SIDEBAR, SIDEBAR_SEARCH_CLICK,
    HISTORY_ROWS as ROWS, HISTORY_SEARCH_ROWS, HISTORY_CLEAR as CLEAR, HISTORY_CLEAR_CLICK,
    ALPINE_RENAME, SIDEBAR_WIDTH, TOP_HISTORY_BUTTON, TOP_HISTORY_PREF, page_crop, seat_px, page_suggestion_crop, SEARCH_ROW,
)
from seat import TARGET, Seat, read_image_text, serve_fixtures

PAGE = page_crop(0, 0, 740, 320)
PAGES = (
    ("alpine", "Alpine Final", "landing one"),
    ("birch", "Birch Grove", "landing two"),
    ("cedar", "Cedar Meadow", "landing three"),
)


def history_path(out):
    return out / "data/browser/history.jsonl"


def parse_history_line(path, number, line):
    try:
        record = json.loads(line)
    except json.JSONDecodeError as error:
        raise ValueError(f"{path}:{number}:{error.colno}: {error.msg}") from error
    if not isinstance(record, dict):
        raise ValueError(f"{path}:{number}: expected a history record object")
    for field in ("t", "t_us"):
        timestamp = record.get(field)
        if field == "t_us" and timestamp is None:
            continue
        if type(timestamp) is not int or not -(2**63) <= timestamp < 2**63:
            raise ValueError(
                f"{path}:{number}: {field} must be a signed 64-bit integer"
            )
    for field in ("url", "title"):
        if not isinstance(record.get(field), str):
            raise ValueError(f"{path}:{number}: {field} must be a string")
    return record


def iter_records(out):
    path = history_path(out)
    try:
        source = path.open("rb")
    except FileNotFoundError:
        return
    with source:
        for number, raw in enumerate(source, 1):
            try:
                line = raw.decode("utf-8")
            except UnicodeDecodeError as error:
                raise ValueError(
                    f"{path}:{number}: invalid UTF-8 at byte {error.start + 1}"
                ) from error
            yield parse_history_line(path, number, line)


def records(out):
    return list(iter_records(out))


def read_visits(out):
    visits = []
    latest = {}
    for line, record in enumerate(iter_records(out), 1):
        url = record["url"]
        kind = record.get("kind")
        if kind == "title":
            if url not in latest:
                raise ValueError(f"{history_path(out)}:{line}: title update has no visit for {url!r}")
            latest[url]["title"] = record["title"]
            continue
        if kind not in (None, "visit"):
            raise ValueError(f"{history_path(out)}:{line}: unknown history record kind {kind!r}")
        visits.append(record)
        if url not in latest or record["t"] >= latest[url]["t"]:
            latest[url] = record
    return visits, latest


def read_visit_titles(out):
    visits, latest = read_visits(out)
    return visits, {url: visit["title"] for url, visit in latest.items()}


def url(base, name):
    return f"{base}/history-{name}.html"


def address_text(seat, text):
    seat.key("l", ("ctrl",))
    seat.type(text)


def navigate(seat, target):
    address_text(seat, target)
    seat.key("Return")


def enlarged_crop(image, bounds, channel="L"):
    with Image.open(image) as original:
        crop = original.crop(bounds)
        gray = crop.convert("L") if channel == "L" else crop.convert("RGB").getchannel(channel)
        crop = ImageOps.autocontrast(gray)
    return crop.resize((crop.width * 3, crop.height * 3))


def region(image, bounds, *, psm=6, channel="L"):
    data = io.BytesIO()
    enlarged_crop(image, bounds, channel).save(data, format="PNG")
    return read_image_text(image, "--psm", str(psm), crop=data.getvalue()).lower().strip()


def word_point(image, bounds, word):
    data = io.BytesIO()
    enlarged_crop(image, bounds).save(data, format="PNG")
    lines = read_image_text(image, "--psm", "6", "tsv", crop=data.getvalue())
    for line in lines.splitlines()[1:]:
        cols = line.split("\t")
        if len(cols) != 12 or word.casefold() not in re.findall(r"[\w]+", cols[11].casefold()):
            continue
        left, top, width, height = map(int, cols[6:10])
        return bounds[0] + (left + width // 2) // 3, bounds[1] + (top + height // 2) // 3
    raise LookupError(f"OCR did not locate {word!r}")


def click_word(seat, image, bounds, word, button="left"):
    seat.click(*word_point(image, bounds, word), button=button)


class Checks:
    def __init__(self):
        self.results = []

    def check(self, seat, name, observe, *, action=None, timeout=12):
        """Poll observable state, preserving the last screenshot and evidence."""
        number = len(self.results) + 1
        slug = f"{number:02d}-{re.sub(r'[^a-z0-9]+', '-', name.lower()).strip('-')}"
        image = seat.out / f"{slug}.png"
        ok, seen = False, ""
        try:
            if action:
                action()
            deadline = time.monotonic() + timeout
            while True:
                # File-only checks also capture evidence; UI checks OCR this frame.
                seat.screenshot(slug)
                ok, seen = observe(image)
                if ok or time.monotonic() >= deadline:
                    break
                time.sleep(0.25)
        except Exception as error:
            seen = f"{type(error).__name__}: {error}"
            try:
                seat.screenshot(slug)
            except Exception as capture_error:
                seen += f"; screenshot failed: {capture_error}"
        print(f"{'PASS' if ok else 'FAIL'} {name}", flush=True)
        if not ok:
            print(f"     observed: {seen}; screenshot: {image}", flush=True)
        self.results.append({"step": name, "ok": bool(ok), "seen": str(seen), "screenshot": str(image)})
        return image


def page_visible(seat, marker):
    def observe(image):
        text = seat.text(image).lower()
        return marker in text, text
    return observe


def panel_contains(*titles):
    def observe(image):
        text = region(image, SIDEBAR)
        return all(title.lower() in text for title in titles), text
    return observe


def history_row_time(image, title):
    try:
        _, y = word_point(image, ROWS, title.split()[0])
    except LookupError:
        return None
    bounds = (SIDEBAR_WIDTH - seat_px(36), y - seat_px(10),
              SIDEBAR_WIDTH - seat_px(3), y + seat_px(10))
    return region(image, bounds, psm=7)


def panel_times(seat, base):
    def observe(image):
        text = region(image, SIDEBAR)
        _, visits = read_visits(seat.out)
        expected = {}
        for name, title, _ in PAGES:
            if url(base, name) in visits:
                local = datetime.fromtimestamp(visits[url(base, name)]["t"] / 1000)
                expected[title.lower()] = local.strftime("%H:%M")
        actual = {title: history_row_time(image, title) for title in expected if title in text}
        ok = "today" in text and len(expected) == len(PAGES) and actual == expected
        return ok, f"expected local times: {expected}; observed: {actual}\n{text}"
    return observe


def visit_page(seat, base, name, marker, title):
    target = url(base, name)

    def observe(image):
        text = region(image, PAGE)
        visits, _ = read_visit_titles(seat.out)
        return marker in text and any(r["url"] == target and r["title"] == title for r in visits), repr(visits) + "\n" + text

    return observe


def appended_title_update(before, after, target):
    if after[: len(before)] != before:
        return False
    draft = next((row for row in reversed(before) if row["url"] == target), None)
    if draft is None or draft["title"] != "Alpine Draft":
        return False
    added = [row for row in after[len(before) :] if row["url"] == target]
    return (
        bool(added)
        and added[-1]["title"] == "Alpine Final"
        and all(row.get("kind") == "title" and row["t"] == draft["t"] for row in added)
    )


def check_title_update(checks, seat, base):
    target = url(base, "alpine")
    before = records(seat.out)

    def observe(image):
        rows = records(seat.out)
        text = region(image, SIDEBAR)
        updated = appended_title_update(before, rows, target)
        _, titles = read_visit_titles(seat.out)
        return updated and titles.get(
            target
        ) == "Alpine Final" and "alpine final" in text, repr(rows) + "\n" + text

    checks.check(
        seat,
        "title change after load appends an update",
        observe,
        action=lambda: seat.click(*ALPINE_RENAME),
    )


def check_visits(checks, seat, base):
    checks.check(seat, "browser opens", page_visible(seat, "new tab"))
    for name, title, marker in PAGES:
        initial_title = "Alpine Draft" if name == "alpine" else title
        checks.check(seat, f"visit {name} renders and records its URL and title",
                     visit_page(seat, base, name, marker, initial_title),
                     action=lambda: navigate(seat, url(base, name)))
        if name == "alpine":
            check_title_update(checks, seat, base)

    def observe(_):
        visits, titles = read_visit_titles(seat.out)
        expected = {url(base, name): title for name, title, _ in PAGES}
        return len(visits) == 3 and titles == expected and all(
            r["t"] > 0 for r in visits
        ), repr(records(seat.out))

    checks.check(seat, "exactly three visits have their final titles in history.jsonl", observe)


def log_offset(seat):
    """Byte position where the next browser log write will start."""
    return (seat.out / "app.log").stat().st_size


def read_log(seat, offset=0):
    with (seat.out / "app.log").open(encoding="utf-8", errors="replace") as log:
        log.seek(offset)
        return log.read()


def tab_for_url(seat, target, offset=0):
    ids = re.findall(
        r'Uri \{ tab: (\d+), uri: "' + re.escape(target) + r'"', read_log(seat, offset)
    )
    return ids[-1] if ids else None


def check_panel(checks, seat, base):
    checks.check(seat, "clock panel lists three visits under Today with local HH:MM", panel_times(seat, base),
                 action=lambda: seat.click(*TOP_HISTORY_BUTTON))

    def filtered(image):
        text = region(image, HISTORY_SEARCH_ROWS)
        return "birch grove" in text and "alpine" not in text and "cedar" not in text, text

    def set_filter():
        seat.key("f", ("ctrl", "shift"))
        seat.type("Birch")

    image = checks.check(seat, "filter retains only matching visit", filtered, action=set_filter)
    existing = tab_for_url(seat, url(base, "cedar"))
    left_offset = log_offset(seat)

    def opened(image):
        text = region(image, PAGE)
        tab = tab_for_url(seat, url(base, "birch"), left_offset)
        return "landing two" in text and existing is not None and tab == existing, f"active tab before={existing}, after={tab}\n{text}"

    checks.check(seat, "left-click loads the visit in the active tab", opened,
                 action=lambda: click_word(seat, image, HISTORY_SEARCH_ROWS, "Birch"))

    def revisit_titles(image):
        text = region(image, ROWS)
        visits, _ = read_visit_titles(seat.out)
        revisits = [r for r in visits if r["url"] == url(base, "birch")]
        ok = len(revisits) == 2 and all(r["title"] == "Birch Grove" for r in revisits) and text.count("birch grove") == 2
        return ok, f"replayed Birch visits: {revisits}\n{text}"

    checks.check(seat, "both Birch visits retain their titles in the open history panel", revisit_titles)

    def clear_filter():
        seat.click(*SIDEBAR_SEARCH_CLICK)
        seat.key("a", ("ctrl",))
        seat.key("BackSpace")

    image = checks.check(seat, "clearing filter restores all visit titles", panel_contains(*(title for _, title, _ in PAGES)),
                         action=clear_filter)

    middle_offset = log_offset(seat)

    def middle_opened(image):
        text = region(image, PAGE)
        tab = tab_for_url(seat, url(base, "cedar"), middle_offset)
        return "landing two" in text and tab is not None and tab != existing, f"active tab={existing}, background tab={tab}\n{text}"

    checks.check(seat, "middle-click loads the visit in a background tab", middle_opened,
                 action=lambda: click_word(seat, image, ROWS, "Cedar", button="middle"))
    checks.check(seat, "both old and new tabs remain in the tab list", panel_contains("Birch Grove", "Cedar Meadow"),
                 action=lambda: seat.click(*TOP_HISTORY_BUTTON))


def check_suggestions(checks, seat, base, expected):
    def observe(image):
        first = region(image, SEARCH_ROW, psm=7)
        # One row more than expected, to notice a page above the limit.
        rows = [region(image, page_suggestion_crop(index)) for index in range(expected + 1)]
        # OCR sometimes reads the "h" of "/history-" as "n"; the page suffix is still unique.
        shown = [any(title.lower() in row and f"-{name}.html" in row for name, title, _ in PAGES)
                 for row in rows]
        return "go to" in first and shown == [True] * expected + [False], f"{first}\n{rows}"

    checks.check(
        seat,
        f"address prefix shows the typed target and {expected} matching history pages",
        observe,
        action=lambda: address_text(seat, base.removeprefix("http://") + "/history-"),
    )
    seat.key("Escape")
    seat.key("Escape")


def check_restart(checks, seat, before, base):
    def persisted(image):
        text = region(image, SIDEBAR)
        data = history_path(seat.out).read_bytes()
        return data == before and all(title.lower() in text for _, title, _ in PAGES), text + f"\nfile unchanged: {data == before}"

    checks.check(seat, "same profile restores history after browser restart", persisted,
                 action=lambda: seat.click(*TOP_HISTORY_BUTTON))
    check_suggestions(checks, seat, base, expected=2)

    def confirmation(image):
        # The confirmation label is red on dark grey; its red channel has
        # more contrast than luminance, and the button contains one text line.
        text = region(image, CLEAR, psm=7, channel="R")
        data = history_path(seat.out).read_bytes()
        return "click again to clear" in text and data == before and bool(data), text + f"\nfile unchanged: {data == before}"

    checks.check(seat, "first Clear history click requests confirmation without erasing", confirmation,
                 action=lambda: seat.click(*HISTORY_CLEAR_CLICK))

    def cleared(image):
        text = region(image, SIDEBAR)
        path = history_path(seat.out)
        return "no history" in text and path.exists() and path.stat().st_size == 0, text + f"\nfile empty: {path.exists() and path.stat().st_size == 0}"

    checks.check(seat, "second Clear history click empties panel and file", cleared,
                 action=lambda: seat.click(*HISTORY_CLEAR_CLICK))


def check_disabled(checks, seat, base):
    checks.check(seat, "disabled-profile browser opens", page_visible(seat, "new tab"))
    for name, _, marker in PAGES:
        target = url(base, name)

        def loaded(image):
            text = region(image, PAGE)
            log = read_log(seat)
            tab = tab_for_url(seat, target)
            uri = f'Uri {{ tab: {tab}, uri: "{target}" }}'
            finished = f'Loading {{ tab: {tab}, loading: false }}'
            return marker in text and uri in log and finished in log.split(uri)[-1] and not records(seat.out), text + f"\nrecords: {records(seat.out)}"

        checks.check(seat, f"history.enabled=false: {name} finishes loading without a visit", loaded,
                     action=lambda: navigate(seat, target))
    def empty(image):
        text = region(image, SIDEBAR)
        rows = records(seat.out)
        return "no history" in text and not rows, text + f"\nrecords: {rows}"

    checks.check(seat, "history remains empty in disabled profile", empty,
                 action=lambda: seat.click(*TOP_HISTORY_BUTTON))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    if (out / "data").exists() or (out / "config").exists() or (out / "disabled").exists():
        parser.error("OUT_DIR must have no existing browser profile")
    checks = Checks()
    app = [str(args.binary.resolve())]
    env = {"RUST_LOG": "browser=debug,warn"}
    preferences = out / "config/browser/prefs.toml"
    preferences.parent.mkdir(parents=True)
    preferences.write_text(TOP_HISTORY_PREF + '"session.restore" = false\n')
    server = serve_fixtures()
    try:
        base = f"http://127.0.0.1:{server.server_port}"
        with Seat(app, out, scale=1.0, env=env) as seat:
            seat.wait_for_window("browser", timeout=45)
            check_visits(checks, seat, base)
            check_panel(checks, seat, base)
            check_suggestions(checks, seat, base, expected=len(PAGES))
        before = history_path(out).read_bytes() if history_path(out).exists() else b""
        (out / "before-restart.jsonl").write_bytes(before)
        (out / "first-app.log").write_bytes((out / "app.log").read_bytes())
        # Use the same three matching pages to test the configured cap after restart.
        with preferences.open("a") as config:
            config.write('"history.suggestions" = 2\n')
        with Seat(app, out, scale=1.0, env=env) as seat:
            seat.wait_for_window("browser", timeout=45)
            checks.check(seat, "restarted browser opens", page_visible(seat, "new tab"))
            check_restart(checks, seat, before, base)
        disabled = out / "disabled"
        prefs = disabled / "config/browser/prefs.toml"
        prefs.parent.mkdir(parents=True)
        prefs.write_text(TOP_HISTORY_PREF + '"history.enabled" = false\n')
        with Seat(app, disabled, scale=1.0, env=env) as seat:
            seat.wait_for_window("browser", timeout=45)
            check_disabled(checks, seat, base)
    finally:
        server.shutdown()
        (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    passed = sum(r["ok"] for r in checks.results)
    total = len(checks.results)
    print(f"{passed}/{total} passed")
    raise SystemExit(0 if passed == total else 1)


if __name__ == "__main__":
    main()
