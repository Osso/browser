"""Prove Recently Closed and History interactions in the private nested seat.

Run from scripts/: python recent_check.py OUT [--binary PATH]
Build the browser and vpointer example first with the same CARGO_TARGET_DIR.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta
import json
import os
from pathlib import Path
import re
import time

from history_check import (
    Checks, PAGE, click_word, history_path, navigate, read_log, records, region,
    tab_for_url, url, word_point,
)
from layout import (
    CLOCK, FIRST_TAB_ROW, HIDDEN_PANELS_BUTTON, HISTORY_DAYS,
    HISTORY_FAVICON_X, HISTORY_FILTER, HIDDEN_PANELS_ROWS, PANEL_TABS, RECENT_ROWS,
    ROOT, SIDEBAR_WIDTH, STYLE, TAB_LIST_REGION, tab_row,
)
from seat import Seat, serve_fixtures

TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))


def contains(bounds, *present, absent=()):
    def observe(image):
        text = region(image, bounds)
        ok = all(word.lower() in text for word in present)
        return ok and all(word.lower() not in text for word in absent), text
    return observe


def modifier_click(seat, point, modifier):
    with ThreadPoolExecutor(max_workers=1) as pool:
        hold = pool.submit(seat.run, "wtype", "-M", modifier, "-s", "500", "-m", modifier)
        time.sleep(0.15)
        seat.click(*point)
        hold.result()


def open_recent(seat):
    seat.click(*HIDDEN_PANELS_BUTTON)
    menu = seat.screenshot("recent-hidden-menu")
    click_word(seat, menu, HIDDEN_PANELS_ROWS, "Recently")


def new_page(seat, target, child=False):
    if child:
        seat.click(*tab_row(2), button="middle")
    else:
        seat.key("t", ("ctrl",))
    navigate(seat, target)


def check_single(checks, seat, base):
    birch = url(base, "birch")
    checks.check(seat, "open Birch above initial tab", contains(PAGE, "landing two"),
                 action=lambda: new_page(seat, birch))
    first = tab_for_url(seat, birch)
    checks.check(seat, "close Birch", contains(TAB_LIST_REGION, "new tab", absent=("birch",)),
                 action=lambda: seat.click(*FIRST_TAB_ROW, button="middle"))

    def listed(image):
        text = region(image, RECENT_ROWS)
        return "recently closed" in text and "birch grove" in text and bool(re.search(r"\d\d:\d\d", text)), text

    image = checks.check(seat, "Recently closed shows Birch with close time", listed,
                         action=lambda: open_recent(seat))
    offset = len(read_log(seat))

    def restored(frame):
        text = region(frame, PAGE)
        tab = tab_for_url(seat, birch, offset)
        return "landing two" in text and tab is not None and tab != first, f"old={first}, restored={tab}\n{text}"

    checks.check(seat, "click restores Birch to its tab position and activates it", restored,
                 action=lambda: click_word(seat, image, RECENT_ROWS, "Birch"))
    checks.check(seat, "restored Birch is above the original New Tab", contains(TAB_LIST_REGION, "Birch", "New Tab"))
    checks.check(seat, "restore removes Birch from Recently closed", contains(RECENT_ROWS, "no closed tabs"),
                 action=lambda: open_recent(seat))
    seat.key("Escape")


def check_branch(checks, seat, base):
    cedar, birch = (url(base, name) for name in ("cedar", "birch"))
    checks.check(seat, "branch parent loads Cedar", contains(PAGE, "landing three"),
                 action=lambda: new_page(seat, cedar))
    checks.check(seat, "branch child loads Birch", contains(PAGE, "landing two"),
                 action=lambda: new_page(seat, birch, child=True))
    fold = (STYLE["MARGIN"] + STYLE["TAB_PADDING"] + STYLE["FAVICON"] // 2, FIRST_TAB_ROW[1])
    checks.check(seat, "folding hides the child", contains(TAB_LIST_REGION, "cedar", absent=("birch",)),
                 action=lambda: seat.click(*fold))
    checks.check(seat, "closing folded parent removes its branch", contains(TAB_LIST_REGION, "new tab", absent=("cedar", "birch")),
                 action=lambda: seat.click(*FIRST_TAB_ROW, button="middle"))
    image = checks.check(seat, "closed branch exposes parent child and branch action", contains(RECENT_ROWS, "cedar", "birch", "branch"),
                         action=lambda: open_recent(seat))
    offset = len(read_log(seat))
    checks.check(seat, "drag restores the whole closed branch", branch_in_log(seat, cedar, birch, offset),
                 action=lambda: seat.drag(word_point(image, RECENT_ROWS, "Cedar"), PANEL_TABS))
    image = checks.check(seat, "restored branch is still folded", contains(TAB_LIST_REGION, "cedar", absent=("birch",)))
    row_y = word_point(image, TAB_LIST_REGION, "Cedar")[1]
    checks.check(seat, "unfold restored branch reveals its child", contains(TAB_LIST_REGION, "cedar", "birch"),
                 action=lambda: seat.click(fold[0], row_y))


def branch_in_log(seat, parent, child, offset):
    def observe(_):
        ids = [tab_for_url(seat, target, offset) for target in (parent, child)]
        return all(ids) and len(set(ids)) == 2, repr(ids)
    return observe


def seed_history(profile, visits):
    path = history_path(profile)
    path.parent.mkdir(parents=True)
    path.write_text("".join(json.dumps({"t": int(at.timestamp() * 1000), "url": target, "title": title}) + "\n"
                            for at, target, title in visits))


def check_domain_and_folding(checks, seat):
    image = checks.check(seat, "history shows a collapsed repeat and yesterday group", contains(
        HISTORY_DAYS, "Birch Grove", "Show 1 more", "Yesterday", absent=("Alpine Final",)),
        action=lambda: seat.click(*CLOCK))
    image = checks.check(seat, "Alt-click opens all history days", contains(HISTORY_DAYS, "Alpine Final", "Birch Grove"),
                         action=lambda: modifier_click(seat, word_point(image, HISTORY_DAYS, "Yesterday"), "alt"))
    image = checks.check(seat, "repeat control reveals the second recorded visit", contains(HISTORY_DAYS, "Birch Grove", absent=("Show 1 more",)),
                         action=lambda: click_word(seat, image, HISTORY_DAYS, "more"))
    birch = word_point(image, HISTORY_DAYS, "Birch")
    checks.check(seat, "favicon filters by exact host without navigating", contains(
        (0, HIDDEN_PANELS_ROWS[1], SIDEBAR_WIDTH, HISTORY_DAYS[3]), "127.0.0.1", "Birch Grove", absent=("Cedar Meadow",)),
        action=lambda: seat.click(HISTORY_FAVICON_X, birch[1]))
    clear_history_filter(seat)


def clear_history_filter(seat):
    seat.click(*HISTORY_FILTER)
    seat.key("a", ("ctrl",))
    seat.key("BackSpace")


def check_menu(checks, seat, base):
    history_menu_action(checks, seat, "Birch", "Copy titles", "titles", clipboard_is(seat, "Birch Grove"))
    history_menu_action(checks, seat, "Cedar", "Copy URLs", "URLs", clipboard_is(seat, url(base.replace("127.0.0.1", "localhost"), "cedar")))
    history_menu_action(checks, seat, "Birch", "Delete visits", "visits", count_title(seat, "Birch Grove", 1))
    history_menu_action(checks, seat, "Birch", "Delete sites", "sites", count_title(seat, "Birch Grove", 0))
    checks.check(seat, "delete site leaves the other host in the history file", count_title(seat, "Cedar Meadow", 1))
    history_menu_action(checks, seat, "Cedar", "Open", "Open", contains(PAGE, "landing three"))


def history_menu_action(checks, seat, visit, label, word, result):
    before = seat.screenshot(f"before-{word}")
    menu = checks.check(seat, f"history context menu shows {label}", contains(HISTORY_DAYS, "Copy URLs", "Delete sites"),
                        action=lambda: click_word(seat, before, HISTORY_DAYS, visit, "right"))
    checks.check(seat, f"history menu {label} changes observable state", result,
                 action=lambda: click_word(seat, menu, HISTORY_DAYS, word))


def count_title(seat, title, expected):
    def observe(_):
        relevant = [record for record in records(seat.out) if record["title"] == title]
        return len(relevant) == expected, repr(relevant)
    return observe


def clipboard_is(seat, expected):
    def observe(_):
        text = seat.run("wl-paste", "--no-newline")
        return text == expected, repr(text)
    return observe


def check_paging_and_drag(checks, seat, base):
    image = checks.check(seat, "first history page stops at fifty visits", contains(HISTORY_DAYS, "Today", "50", absent=("Bottom Birch",)),
                         action=lambda: seat.click(*CLOCK))
    seat.move(*word_point(image, HISTORY_DAYS, "Today"))
    image = checks.check(seat, "scrolling at bottom loads the next history page", contains(HISTORY_DAYS, "Bottom Birch"),
                         action=lambda: scroll_down(seat))
    point = word_point(image, HISTORY_DAYS, "Birch")
    offset = len(read_log(seat))
    checks.check(seat, "selected history visits drop as tabs on the Tabs panel", branch_in_log(
        seat, url(base, "birch"), url(base, "cedar"), offset),
        action=lambda: drag_selected(seat, image, point))


def scroll_down(seat):
    for _ in range(10):
        seat.scroll(16)
        time.sleep(0.12)


def drag_selected(seat, image, birch):
    cedar = word_point(image, HISTORY_DAYS, "Cedar")
    modifier_click(seat, birch, "ctrl")
    modifier_click(seat, cedar, "ctrl")
    seat.drag(birch, PANEL_TABS)


def run_case(app, profile, case):
    checks = Checks()
    with Seat(app, profile, scale=1.0, env={"RUST_LOG": "browser=debug,warn"}) as seat:
        seat.wait_for_window("browser")
        case(checks, seat)
    (profile / "results.json").write_text(json.dumps(checks.results, indent=2))
    return sum(check["ok"] for check in checks.results), len(checks.results)


def history_fixture(profile, base):
    today = datetime.now().replace(hour=12, minute=0, second=0, microsecond=0)
    local = base.replace("127.0.0.1", "localhost")
    seed_history(profile, [
        (today - timedelta(days=1), url(base, "alpine"), "Alpine Final"),
        (today, url(base, "birch"), "Birch Grove"),
        (today + timedelta(minutes=1), url(base, "birch"), "Birch Grove"),
        (today + timedelta(minutes=2), url(local, "cedar"), "Cedar Meadow"),
    ])


def paging_fixture(profile, base):
    now = datetime.now().replace(hour=12, minute=0, second=0, microsecond=0)
    visits = [(now + timedelta(minutes=index), f"{base}/entry-{index}", f"Entry {index}")
              for index in range(2, 56)]
    visits.extend((now + timedelta(minutes=index), url(base, name), f"Bottom {name.title()}")
                  for index, name in enumerate(("birch", "cedar")))
    seed_history(profile, visits)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    server = serve_fixtures()
    base = f"http://127.0.0.1:{server.server_port}"
    app = [str(args.binary.resolve())]
    try:
        history_fixture(out / "history", base)
        paging_fixture(out / "paging", base)
        runs = (
            run_case(app, out / "closed", lambda c, s: check_single(c, s, base)),
            run_case(app, out / "branch", lambda c, s: check_branch(c, s, base)),
            run_case(app, out / "history", lambda c, s: (check_domain_and_folding(c, s), check_menu(c, s, base))),
            run_case(app, out / "paging", lambda c, s: check_paging_and_drag(c, s, base)),
        )
    finally:
        server.shutdown()
        server.server_close()
    passed, total = map(sum, zip(*runs))
    print(f"{passed}/{total} passed; evidence: {out}")
    return 0 if passed == total else 1


if __name__ == "__main__":
    raise SystemExit(main())
