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
import shutil
import tempfile
import time

from PIL import Image

from history_check import (
    Checks, PAGE, click_word, history_path, log_offset, navigate, read_log, read_visits, region,
    tab_for_url, url, word_point,
)
from layout import (
    BOTTOM_HISTORY, BOTTOM_RECENT, FIRST_TAB_ROW, FOOTER_TOP, HIDDEN_PANELS_BUTTON, HIDDEN_PANELS_ROWS,
    HISTORY_DAYS, HISTORY_FAVICON_X, HISTORY_SEARCH_ROWS, PANEL_TABS, RECENT_ROWS, ROOT, SCREEN_HEIGHT,
    SIDEBAR_SEARCH_CLICK, SIDEBAR_SEARCH_REGION, SIDEBAR_WIDTH, STYLE, TAB_LIST_REGION, TAB_LIST_TOP,
    TAB_PITCH, TOP_HISTORY_BUTTON, TOP_HISTORY_PREF, seat_px, sidebar_button, tab_row,
)
from seat import FIXTURES, Seat, serve_fixtures
from tab_menu_check import text_positions
from session_store import read_session

FAVICON_COLOR = (24, 229, 183)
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


def open_hidden_panel(seat, label):
    seat.click(*HIDDEN_PANELS_BUTTON)
    deadline = time.monotonic() + 6
    while time.monotonic() < deadline:
        menu = seat.screenshot(f"hidden-menu-{label.lower()}")
        try:
            point = word_point(menu, HIDDEN_PANELS_ROWS, label)
        except LookupError:
            time.sleep(0.2)
            continue
        seat.click(*point)
        return
    raise RuntimeError(f"hidden-panels menu did not show {label!r}")


def open_recent(seat):
    seat.click(*BOTTOM_RECENT)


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
    checks.check(seat, "Birch receives its site favicon", favicon_loaded(seat, first))
    checks.check(seat, "close Birch", contains(TAB_LIST_REGION, "new tab", absent=("birch",)),
                 action=lambda: seat.click(*FIRST_TAB_ROW, button="middle"))

    def listed(image):
        text = region(image, RECENT_ROWS)
        if "recently closed" not in text or "birch grove" not in text:
            return False, text
        _, y = recent_row(image, "Birch")
        time_bounds = (SIDEBAR_WIDTH - 45, y - seat_px(11), SIDEBAR_WIDTH - 4, y + seat_px(11))
        clock = region(image, time_bounds, psm=7)
        x = 2 * STYLE["MARGIN"] + seat_px(6) + STYLE["FAVICON"] // 2
        with Image.open(image) as screen:
            pixel = screen.convert("RGB").getpixel((x, y))
        # OCR sometimes drops the colon of the close time ("21:18" -> "2118").
        matched = pixel == FAVICON_COLOR and bool(re.search(r"\d\d:?\d\d", clock))
        return matched, f"favicon={pixel}; time={clock!r}\n{text}"

    image = checks.check(seat, "Recently closed shows Birch with its favicon and close time", listed,
                         action=lambda: open_recent(seat))
    offset = log_offset(seat)

    def restored(frame):
        text = region(frame, PAGE)
        tab = tab_for_url(seat, birch, offset)
        return "landing two" in text and tab is not None and tab != first, f"old={first}, restored={tab}\n{text}"

    checks.check(seat, "click restores Birch to its tab position and activates it", restored,
                 action=lambda: seat.click(*recent_row(image, "Birch")))
    checks.check(seat, "restored Birch is above the original New Tab", titles_in_order("Birch Grove", "New Tab"))
    checks.check(seat, "restore removes Birch from Recently closed", contains(RECENT_ROWS, "no closed tabs"),
                 action=lambda: open_recent(seat))
    seat.key("Escape")
    checks.check(seat, "close the restored tab again", titles_in_order("New Tab"),
                 action=lambda: seat.click(*FIRST_TAB_ROW, button="middle"))
    offset = log_offset(seat)
    checks.check(seat, "Ctrl+Shift+T restores the same newest entry", restored,
                 action=lambda: seat.key("t", ("ctrl", "shift")))
    checks.check(seat, "shortcut consumes the Recently closed entry", contains(RECENT_ROWS, "no closed tabs"),
                 action=lambda: open_recent(seat))
    checks.check(seat, "History paints Birch's live favicon", visit_favicon_visible(),
                 action=lambda: seat.click(*TOP_HISTORY_BUTTON))


def titles_in_order(*titles, absent=()):
    def observe(image):
        text = region(image, TAB_LIST_REGION)
        positions = [text.find(title.lower()) for title in titles]
        ordered = -1 not in positions and positions == sorted(positions)
        return ordered and all(title.lower() not in text for title in absent), text
    return observe


def favicon_loaded(seat, tab):
    def observe(_):
        marker = f"Favicon {{ tab: {tab}, present: true }}"
        return marker in read_log(seat), marker
    return observe


def visit_favicon_visible():
    def observe(image):
        try:
            _, y = word_point(image, HISTORY_DAYS, "Birch")
        except LookupError as error:
            return False, str(error)
        with Image.open(image) as screen:
            pixel = screen.convert("RGB").getpixel((HISTORY_FAVICON_X, y))
        return pixel == FAVICON_COLOR, f"history favicon={pixel}"
    return observe


def close_folded(checks, seat):
    warning = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 2 * TAB_PITCH)

    def has_confirm(image):
        points = text_positions(image, "Close tabs", warning)
        return bool(points), str(points)

    image = checks.check(seat, "folded close asks before removing both tabs", has_confirm,
                         action=lambda: seat.click(*FIRST_TAB_ROW, button="middle"))
    confirm, = text_positions(image, "Close tabs", warning)
    seat.click(*confirm)


def check_branch(checks, seat, base):
    cedar, birch = (url(base, name) for name in ("cedar", "birch"))
    open_hidden_panel(seat, "Reddit")
    checks.check(seat, "Reddit panel keeps a sibling open", contains(PAGE, "landing one"),
                 action=lambda: new_page(seat, url(base, "alpine")))
    checks.check(seat, "branch parent loads Cedar", contains(PAGE, "landing three"),
                 action=lambda: new_page(seat, cedar))
    checks.check(seat, "branch child loads Birch", contains(PAGE, "landing two"),
                 action=lambda: new_page(seat, birch, child=True))
    fold = (STYLE["MARGIN"] + STYLE["TAB_PADDING"] + STYLE["FAVICON"] // 2, FIRST_TAB_ROW[1])
    checks.check(seat, "folding hides the child", contains(TAB_LIST_REGION, "cedar", absent=("birch",)),
                 action=lambda: seat.click(*fold))
    close_folded(checks, seat)
    checks.check(seat, "closing folded parent removes its branch", contains(TAB_LIST_REGION, "alpine", absent=("cedar", "birch")))
    image = checks.check(seat, "closed branch exposes parent child and branch action", contains(RECENT_ROWS, "cedar", "birch", "branch"),
                         action=lambda: open_recent(seat))
    offset = log_offset(seat)
    checks.check(seat, "Branch button restores both tabs with their work container", opened_tabs(seat, [cedar, birch], offset, "work"),
                 action=lambda: click_word(seat, image, RECENT_ROWS, "Branch"))
    seat.key("Escape")
    checks.check(seat, "branch restores at its original Reddit position and stays folded", titles_in_order("Cedar Meadow", "Alpine", absent=("Birch",)))
    close_folded(checks, seat)
    checks.check(seat, "close the restored branch again", contains(TAB_LIST_REGION, "alpine", absent=("cedar", "birch")))
    image = checks.check(seat, "Recently closed lists the branch again",
                         contains(RECENT_ROWS, "recently closed", "cedar", "birch", "branch"),
                         action=lambda: open_recent(seat))
    offset = log_offset(seat)
    checks.check(seat, "drag restores the whole branch with its work container", opened_tabs(seat, [cedar, birch], offset, "work"),
                 action=lambda: seat.drag(recent_row(image, "Cedar"), PANEL_TABS))
    image = checks.check(seat, "dragged branch appears after New Tab in Tabs and stays folded", titles_in_order("New Tab", "Cedar Meadow"),
                         action=lambda: seat.click(*PANEL_TABS))
    checks.check(seat, "unfold restored branch reveals its child", contains(TAB_LIST_REGION, "cedar", "birch"),
                 action=lambda: seat.click(fold[0], word_point(image, TAB_LIST_REGION, "Cedar")[1]))


def recent_row(image, title):
    # Undo notices above the popup can contain the same tab titles.
    _, heading = word_point(image, RECENT_ROWS, "Recently")
    left, _, right, bottom = RECENT_ROWS
    return word_point(image, (left, heading + seat_px(12), right, bottom), title)


def opened_tabs(seat, targets, offset, container=None):
    def observe(_):
        ids = [tab_for_url(seat, target, offset) for target in targets]
        log = read_log(seat, offset)
        sessions = [f'ContainerChanged {{ tab: {tab}, container: Some("{container}") }}' in log for tab in ids]
        distinct = all(ids) and len(set(ids)) == len(targets)
        return distinct and (container is None or all(sessions)), f"ids={ids}, expected container={container}, match={sessions}"
    return observe


def seed_history(profile, visits):
    path = history_path(profile)
    path.parent.mkdir(parents=True)
    path.write_text("".join(json.dumps({"t": int(at.timestamp() * 1000), "url": target, "title": title}) + "\n"
                            for at, target, title in visits))


def check_domain_and_folding(checks, seat):
    image = checks.check(seat, "history shows a collapsed repeat and yesterday group", contains(
        HISTORY_DAYS, "Birch Grove", "Show 1 more", "Yesterday", absent=("Alpine Final",)),
        action=lambda: seat.click(*TOP_HISTORY_BUTTON))
    image = checks.check(seat, "Alt-click opens all history days", contains(HISTORY_DAYS, "Alpine Final", "Birch Grove"),
                         action=lambda: modifier_click(seat, word_point(image, HISTORY_DAYS, "Yesterday"), "alt"))
    image = checks.check(seat, "repeat control reveals the second recorded visit", contains(HISTORY_DAYS, "Birch Grove", absent=("Show 1 more",)),
                         action=lambda: click_word(seat, image, HISTORY_DAYS, "more"))
    birch = word_point(image, HISTORY_DAYS, "Birch")
    tooltip_bounds = (SIDEBAR_WIDTH + 3, birch[1] + 14, 2 * SIDEBAR_WIDTH, birch[1] + 70)
    checks.check(seat, "hovering a visit reveals its URL", contains(tooltip_bounds, "history-birch"),
                 action=lambda: seat.move(*birch))
    checks.check(seat, "favicon filters by exact host without navigating", contains(
        (0, HIDDEN_PANELS_ROWS[1], SIDEBAR_WIDTH, HISTORY_DAYS[3]), "127.0.0.1", "Birch Grove", absent=("Cedar Meadow",)),
        action=lambda: seat.click(HISTORY_FAVICON_X, birch[1]))
    checks.check(seat, "clearing the domain filter restores both hosts", contains(HISTORY_DAYS, "Cedar Meadow", "Birch Grove"),
                 action=lambda: clear_history_filter(seat))


def clear_history_filter(seat):
    seat.click(*SIDEBAR_SEARCH_CLICK)
    seat.key("a", ("ctrl",))
    seat.key("BackSpace")


def check_menu(checks, seat, base):
    history_menu_action(checks, seat, "Birch", "Copy titles", "titles", clipboard_is(seat, "Birch Grove"))
    history_menu_action(checks, seat, "Cedar", "Copy URLs", "URLs", clipboard_is(seat, url(base.replace("127.0.0.1", "localhost"), "cedar")))
    history_menu_action(checks, seat, "Birch", "Delete visits", "visits", deletion_visible(seat, "Birch Grove", 1))
    check_prefix_delete_keeps_search(checks, seat)
    checks.check(seat, "delete site removes a suffix-host URL with the same prefix", count_title(seat, "Suffix Page", 0))
    checks.check(seat, "delete site leaves the other scheme in the history file", count_title(seat, "Other Scheme", 1))
    checks.check(seat, "delete site leaves staged local history intact", count_title(seat, "Cedar Meadow", 1))
    history_menu_action(checks, seat, "Cedar", "Open", "Open", contains(PAGE, "landing three"))
    seat.click(*TOP_HISTORY_BUTTON)
    image = checks.check(seat, "explicit header control reopens the History panel",
                         contains(HISTORY_DAYS, "Today", "Cedar Meadow"),
                         action=lambda: seat.click(*TOP_HISTORY_BUTTON))
    check_history_row_drop(checks, seat, base, image)


def check_open_selection(checks, seat, base):
    image = checks.check(
        seat,
        "both visits visible before selection",
        contains(HISTORY_DAYS, "Birch Grove", "Cedar Meadow"),
        action=lambda: seat.click(*TOP_HISTORY_BUTTON),
    )

    def select_both(frame):
        # Select the older visit first. Open must use list order, not click order.
        for word in ("Birch", "Cedar"):
            modifier_click(seat, word_point(frame, HISTORY_DAYS, word), "ctrl")

    select_both(image)
    history_menu_action(
        checks,
        seat,
        "Birch",
        "Copy titles",
        "titles",
        clipboard_is(seat, "Cedar Meadow\nBirch Grove"),
    )
    select_both(seat.screenshot("before-open-selection"))
    history_menu_action(
        checks, seat, "Birch", "Open", "Open", contains(PAGE, "landing three")
    )

    def only_cedar(_):
        state = read_session(seat.out / "data/browser/session.json")[
            "windows"
        ][0]
        tabs = state["tabs"]
        urls = [tab["url"] for tab in tabs]
        active = next(tab["url"] for tab in tabs if tab["id"] == state["active_tab"])
        return len(tabs) == 2 and urls.count("") == 1 and active == url(
            base, "cedar"
        ), repr(urls)

    checks.check(seat, "Open adds only the first visible selected visit", only_cedar)


def check_delete_selection(checks, seat):
    def search():
        seat.click(*TOP_HISTORY_BUTTON)
        seat.key("f", ("ctrl", "shift"))
        seat.type("Archive")

    image = checks.check(
        seat,
        "filter shows three matching visits",
        contains(HISTORY_SEARCH_ROWS, "Birch", "Cedar", "Maple", absent=("Alpine",)),
        action=search,
    )
    before, _ = read_visits(seat.out)
    for word in ("Birch", "Cedar"):
        modifier_click(seat, word_point(image, HISTORY_SEARCH_ROWS, word), "ctrl")

    def retained(frame):
        visits, _ = read_visits(seat.out)
        expected = [
            row for row in before if row["title"] in ("Archive Maple", "Alpine Notes")
        ]
        query = region(frame, SIDEBAR_SEARCH_REGION, psm=7)
        rows = region(frame, HISTORY_SEARCH_ROWS)
        ok = (
            len(expected) == 2
            and visits == expected
            and "archive" in query
            and "maple" in rows
            and all(word not in rows for word in ("birch", "cedar", "alpine"))
        )
        return ok, f"query={query!r}; rows={rows!r}; persisted={visits!r}"

    history_menu_action(
        checks,
        seat,
        "Birch",
        "Delete visits",
        "visits",
        retained,
        visits_region=HISTORY_SEARCH_ROWS,
    )


def delete_selection_fixture(profile, base):
    now = datetime.now().replace(hour=12, minute=0, second=0, microsecond=0)
    # Birch and Maple have the same URL but are distinct visits.
    pages = [
        ("birch", "Archive Birch"),
        ("cedar", "Archive Cedar"),
        ("birch", "Archive Maple"),
        ("alpine", "Alpine Notes"),
    ]
    seed_history(
        profile,
        [
            (now + timedelta(minutes=i), url(base, name), title)
            for i, (name, title) in enumerate(pages)
        ],
    )
    history_preferences(profile)


def check_footer(checks, seat, base):
    checks.check(
        seat,
        "the Tabs tree contains Cedar before opening footer controls",
        contains(TAB_LIST_REGION, "Cedar Meadow"),
        action=lambda: navigate(seat, url(base, "cedar")),
    )
    overlay = (0, SCREEN_HEIGHT // 4, SIDEBAR_WIDTH, FOOTER_TOP)
    checks.check(seat, "bottom History opens an overlay over the surviving Tabs tree", contains(overlay, "History", "Today", "Cedar Meadow"),
                 action=lambda: seat.click(*BOTTOM_HISTORY))
    checks.check(seat, "closing the bottom History overlay leaves the tab tree", contains(TAB_LIST_REGION, "Cedar Meadow", absent=("Today",)),
                 action=lambda: seat.click(*BOTTOM_HISTORY))
    checks.check(seat, "bottom Recently closed opens at the bottom of the tab sidebar", contains((0, SCREEN_HEIGHT - 140, SIDEBAR_WIDTH, SCREEN_HEIGHT), "Recently closed"),
                 action=lambda: seat.click(*BOTTOM_RECENT))


def check_prefix_delete_keeps_search(checks, seat):
    def filter_reference():
        seat.key("Escape")
        seat.key("f", ("ctrl", "shift"))
        seat.type("Reference")

    search_area = (0, HIDDEN_PANELS_ROWS[1], SIDEBAR_WIDTH, HISTORY_DAYS[3])
    checks.check(seat, "History can filter to the selected site", contains(search_area, "Reference", absent=("Cedar Meadow",)),
                 action=filter_reference)
    history_menu_action(checks, seat, "Reference", "Delete sites", "sites", count_title(seat, "Reference", 0),
                        visits_region=HISTORY_SEARCH_ROWS)
    def query_retained(image):
        query = region(image, SIDEBAR_SEARCH_REGION, psm=7)
        rows = region(image, HISTORY_SEARCH_ROWS)
        return "reference" in query and "no history" in rows and "cedar meadow" not in rows, f"{query!r}; {rows!r}"

    checks.check(seat, "Delete sites retains the query and displays no matching visits", query_retained)
    seat.key("Escape")


def check_history_row_drop(checks, seat, base, image):
    cedar = url(base.replace("127.0.0.1", "localhost"), "cedar")
    offset = log_offset(seat)
    checks.check(seat, "dropping on a tab row opens a new tab", opened_tabs(seat, [cedar], offset),
                 action=lambda: seat.drag(word_point(image, HISTORY_DAYS, "Cedar"), FIRST_TAB_ROW))
    both = title_count(TAB_LIST_REGION, "Cedar Meadow", 2)
    image = checks.check(seat, "the new tab appears under its drop target", both)

    def fold_parent():
        shown, text = both(image)
        if not shown:
            raise RuntimeError(f"tab row did not have a visible child: {text}")
        x = STYLE["MARGIN"] + STYLE["TAB_PADDING"] + STYLE["FAVICON"] // 2
        seat.click(x, FIRST_TAB_ROW[1])

    checks.check(seat, "folding the drop target hides that child", title_count(TAB_LIST_REGION, "Cedar Meadow", 1),
                 action=fold_parent)


def title_count(bounds, title, expected):
    def observe(image):
        text = region(image, bounds)
        return text.count(title.lower()) == expected, text
    return observe


def history_menu_action(checks, seat, visit, label, word, result, *, visits_region=HISTORY_DAYS):
    before = seat.screenshot(f"before-{word}")
    menu = checks.check(seat, f"history context menu shows {label}", contains(HISTORY_DAYS, "Copy URLs", "Delete sites"),
                        action=lambda: click_word(seat, before, visits_region, visit, "right"))
    checks.check(seat, f"history menu {label} changes observable state", result,
                 action=lambda: click_word(seat, menu, HISTORY_DAYS, word))


def deletion_visible(seat, title, expected):
    def observe(image):
        persisted, detail = count_title(seat, title, expected)(image)
        text = region(image, HISTORY_DAYS)
        menu_closed = "delete sites" not in text
        row_visible = title.lower() in text
        return persisted and menu_closed and row_visible == bool(expected), f"{detail}\n{text}"
    return observe


def count_title(seat, title, expected):
    def observe(_):
        visits, _ = read_visits(seat.out)
        relevant = [visit for visit in visits if visit["title"] == title]
        return len(relevant) == expected, repr(relevant)
    return observe


def clipboard_is(seat, expected):
    def observe(_):
        text = seat.run("wl-paste", "--no-newline")
        return text == expected, repr(text)
    return observe


def check_paging_and_drag(checks, seat, base):
    image = checks.check(seat, "history shows the total and the first visits", contains(HISTORY_DAYS, "Today", "56", "Entry 55", absent=("Bottom Birch",)),
                         action=lambda: seat.click(*TOP_HISTORY_BUTTON))
    seat.move(*word_point(image, HISTORY_DAYS, "Today"))
    image = checks.check(seat, "scrolling at bottom loads the next history page", contains(HISTORY_DAYS, "Bottom Birch"),
                         action=lambda: scroll_down(seat))
    point = word_point(image, HISTORY_DAYS, "Birch")
    offset = log_offset(seat)
    checks.check(seat, "selected history visits drop as tabs on the Tabs panel", opened_tabs(
        seat, [url(base, "birch"), url(base, "cedar")], offset),
        action=lambda: drag_selected(seat, image, point))


def scroll_down(seat):
    for _ in range(10):
        seat.scroll(16)
        time.sleep(0.12)


def drag_selected(seat, image, birch):
    cedar = word_point(image, HISTORY_DAYS, "Cedar")
    modifier_click(seat, birch, "ctrl")
    modifier_click(seat, cedar, "ctrl")
    seat.drag(birch, sidebar_button(1))


def run_case(app, profile, case):
    checks = Checks()
    try:
        with Seat(app, profile, scale=1.0, env={"RUST_LOG": "browser=debug,warn"}) as seat:
            seat.wait_for_window("browser")
            case(checks, seat)
    finally:
        (profile / "results.json").write_text(json.dumps(checks.results, indent=2))
    return sum(check["ok"] for check in checks.results), len(checks.results)


def history_fixture(profile, base):
    today = datetime.now().replace(hour=12, minute=0, second=0, microsecond=0)
    local = base.replace("127.0.0.1", "localhost")
    seed_history(profile, [
        (today - timedelta(days=1), url(base, "alpine"), "Alpine Final"),
        (today - timedelta(days=1, minutes=3), "http://notes.test/other", "Other Scheme"),
        (today - timedelta(days=1, minutes=2), "https://notes.test.more/page", "Suffix Page"),
        (today - timedelta(days=1, minutes=1), "https://notes.test/reference", "Reference"),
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


def branch_container(profile):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text('[[container]]\nid="work"\nname="Work"\ncolor="orange"\nicon="briefcase"\n')
    (config / "prefs.toml").write_text('"panels.reddit.default_container" = "work"\n' + PLACEMENT_PREF)


PLACEMENT_PREF = '"tabs.move_new_tab" = "start"\n'


def history_preferences(profile, extra=""):
    config = profile / "config/browser"
    config.mkdir(parents=True)
    (config / "prefs.toml").write_text(TOP_HISTORY_PREF + extra)


def run_suite(out, app, fixtures):
    for name in ("alpine", "birch", "cedar"):
        file = f"history-{name}.html"
        shutil.copyfile(FIXTURES / file, fixtures / file)
    Image.new("RGB", (32, 32), FAVICON_COLOR).save(fixtures / "favicon.ico")
    server = serve_fixtures(fixtures)
    base = f"http://127.0.0.1:{server.server_port}"
    try:
        history_preferences(out / "closed", PLACEMENT_PREF)
        branch_container(out / "branch")
        history_fixture(out / "history", base)
        history_preferences(out / "history")
        now = datetime.now().replace(hour=12, minute=0, second=0, microsecond=0)
        seed_history(out / "open-selection", [(now, url(base, "birch"), "Birch Grove"),
                                              (now + timedelta(minutes=1), url(base, "cedar"), "Cedar Meadow")])
        history_preferences(out / "open-selection")
        delete_selection_fixture(out / "delete-selection", base)
        paging_fixture(out / "paging", base)
        history_preferences(out / "paging")
        return (
            run_case(app, out / "closed", lambda c, s: check_single(c, s, base)),
            run_case(app, out / "branch", lambda c, s: check_branch(c, s, base)),
            run_case(app, out / "history", lambda c, s: (check_domain_and_folding(c, s), check_menu(c, s, base))),
            run_case(app, out / "open-selection", lambda c, s: check_open_selection(c, s, base)),
            run_case(app, out / "delete-selection", check_delete_selection),
            run_case(app, out / "paging", lambda c, s: check_paging_and_drag(c, s, base)),
            run_case(app, out / "footer", lambda c, s: check_footer(c, s, base)),
        )
    finally:
        server.shutdown()
        server.server_close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--binary", type=Path, default=TARGET / "debug/browser")
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True)
    app = [str(args.binary.resolve())]
    with tempfile.TemporaryDirectory(dir=out) as fixtures:
        runs = run_suite(out, app, Path(fixtures))
    passed, total = map(sum, zip(*runs))
    print(f"{passed}/{total} passed; evidence: {out}")
    return 0 if passed == total else 1


if __name__ == "__main__":
    raise SystemExit(main())
