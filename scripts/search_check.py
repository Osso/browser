"""Verify sidebar and address panel search in a private nested Wayland seat.

From scripts/: python search_check.py OUT (CARGO_TARGET_DIR selects the build).
Build the browser and the vpointer example in that target first.
"""

import argparse
import json
import os
import tempfile
from pathlib import Path

from PIL import Image

from history_check import Checks, click_word, navigate, region
from layout import (
    BOOKMARKS_WITH_TOP_HISTORY, HISTORY_SEARCH_HEADER, MARGIN, ROOT, SEARCH_BOTTOM, SIDEBAR_SEARCH_CLICK,
    SIDEBAR_SEARCH_REGION, SIDEBAR_SEARCH_RESULTS, SIDEBAR_WIDTH, STYLE, SUGGESTIONS, TAB_HEIGHT,
    TAB_LIST_REGION, TAB_PITCH, TOP_HISTORY_BUTTON, TOP_HISTORY_PREF, page_crop, sidebar_button, tab_row,
)
from seat import Seat, serve_fixtures

PAGES = {
    "pine": ("Pine Parent", "PINE LANDING"),
    "orchard-route": ("Cobalt Branch", "COBALT LANDING"),
    "amber": ("Orchard Amber", "AMBER LANDING"),
    "quartz": ("Quartz Noise", "QUARTZ LANDING"),
}
TITLE_BOX = page_crop(2, 4, 540, 90)
# Result menus open inside the sidebar; a wider crop lets OCR merge page headings into menu lines.
RESULT_MENU = (0, SEARCH_BOTTOM, SIDEBAR_WIDTH, 560)
CTRL = ("ctrl",)
BOOKMARK_FIXTURE_PREF = '"tabs.askNewBookmarkPlace" = false\n'


def write_fixtures(directory):
    for slug, (title, heading) in PAGES.items():
        (directory / f"{slug}.html").write_text(
            f"<!doctype html><meta charset=utf-8><title>{title}</title><h1>{heading}</h1>"
        )


def start_browser(binary, out):
    return Seat([str(binary)], out, scale=1.0, env={"RUST_LOG": "browser=debug,warn"})


def press_search(seat, text):
    seat.key("f", ("ctrl", "shift"))
    seat.type(text)


def panel_text(inside, outside=(), bounds=SIDEBAR_SEARCH_RESULTS):
    def observe(image):
        text = region(image, bounds)
        shown = all(name in text for name in inside)
        hidden = all(name not in text for name in outside)
        return shown and hidden, text
    return observe


def page_text(heading):
    def observe(image):
        text = region(image, TITLE_BOX)
        return heading.lower() in text, text
    return observe


def accent_pixels(image, bounds):
    with Image.open(image) as source:
        pixels = source.convert("RGB").crop(bounds).get_flattened_data()
        return sum(1 for red, green, blue in pixels if red < 130 and green > 155 and blue > 205)


def filtered_tree(image):
    visible, text = panel_text(("orchard amber", "pine parent", "cobalt branch"), ("quartz noise",))(image)
    left, top, right, _ = SIDEBAR_SEARCH_RESULTS
    colors = [accent_pixels(image, (left, top + row * TAB_PITCH, right, top + row * TAB_PITCH + TAB_HEIGHT))
              for row in range(3)]
    query = region(image, SIDEBAR_SEARCH_REGION, psm=7)
    return visible and colors[0] > 5 and colors[1] == 0 and colors[2] > 5 and "orchard" in query and "2" in query, f"{text}\n{query}\naccent pixels: {colors}"


def selected_row(number):
    def observe(image):
        top = SEARCH_BOTTOM + MARGIN + number * TAB_PITCH
        bounds = (SIDEBAR_WIDTH - 13, top, SIDEBAR_WIDTH - MARGIN, top + TAB_HEIGHT)
        count = accent_pixels(image, bounds)
        return count > 15, f"selection border pixels in row {number}: {count}"
    return observe


def seed_tabs(checks, seat, base):
    def load(slug, new=False):
        if new:
            seat.key("t", CTRL)
        navigate(seat, f"{base}/{slug}.html")

    for index, slug in enumerate(PAGES):
        def action(slug=slug, index=index):
            if index == 1:
                seat.click(*tab_row(1), button="middle")
            load(slug, new=index > 1)

        checks.check(seat, f"load {slug} fixture", page_text(PAGES[slug][1]), action=action)
    favicon_x = MARGIN + STYLE["TAB_PADDING"] + STYLE["FAV_MARGIN"] + STYLE["FAVICON"] // 2
    checks.check(seat, "fold Pine and hide Cobalt before filtering",
                 panel_text(("quartz noise", "orchard amber", "pine parent"), ("cobalt branch",), TAB_LIST_REGION),
                 action=lambda: seat.click(favicon_x, tab_row(2)[1]))


def check_tree(checks, seat):
    checks.check(seat, "live title and URL matches show with a retained ancestor and count", filtered_tree,
                 action=lambda: press_search(seat, "Orchard"))
    checks.check(seat, "Down selects the first matching row", selected_row(0), action=lambda: seat.key("Down"))
    checks.check(seat, "Alt+Down skips the ancestor to select the second result", selected_row(2), action=lambda: seat.key("Down", ("alt",)))
    checks.check(seat, "Up selects the preceding match", selected_row(0), action=lambda: seat.key("Up"))

    def restored(image):
        opened, heading = page_text("AMBER LANDING")(image)
        folded, text = panel_text(("quartz noise", "pine parent"), ("cobalt branch", "search sidebar"), TAB_LIST_REGION)(image)
        return opened and folded, f"{heading}\n{text}"

    checks.check(seat, "Enter activates the result and preserves the original fold", restored, action=lambda: seat.key("Return"))
    checks.check(seat, "a new query starts from no selection", filtered_tree, action=lambda: press_search(seat, "Orchard"))
    checks.check(seat, "Up from no selection selects the last match", selected_row(2), action=lambda: seat.key("Up"))
    checks.check(seat, "Enter activates the URL-only match", page_text("COBALT LANDING"), action=lambda: seat.key("Return"))


def check_result_menu(checks, seat):
    press_search(seat, "Orchard")

    def selected_matches(image):
        first = selected_row(0)(image)
        ancestor = selected_row(1)(image)
        second = selected_row(2)(image)
        return first[0] and not ancestor[0] and second[0], (first[1], ancestor[1], second[1])

    checks.check(seat, "Ctrl+Shift+A selects both matches but not their ancestor", selected_matches,
                 action=lambda: seat.key("a", ("ctrl", "shift")))
    menu = checks.check(seat, "Shift+F10 opens the tab result menu", panel_text(("copy titles",), bounds=RESULT_MENU),
                        action=lambda: seat.key("F10", ("shift",)))

    def copied(image):
        baseline, text = panel_text(("quartz noise",), ("search sidebar", "copy titles"), TAB_LIST_REGION)(image)
        clipboard = seat.run("wl-paste", "--no-newline")
        return baseline and clipboard == "Orchard Amber\nCobalt Branch", f"{text}\nclipboard: {clipboard!r}"

    checks.check(seat, "Copy titles acts on the two matches and clears search by default", copied,
                 action=lambda: click_word(seat, menu, RESULT_MENU, "titles"))


def check_bookmarks_and_history(checks, seat, base):
    seat.key("d", CTRL)
    navigate(seat, f"{base}/quartz.html")
    checks.check(seat, "unmatched fixture is visible before bookmarking", page_text("QUARTZ LANDING"))
    seat.key("d", CTRL)
    checks.check(seat, "Bookmarks shows both fixture links", panel_text(("cobalt branch", "quartz noise"), bounds=TAB_LIST_REGION),
                 action=lambda: seat.click(*BOOKMARKS_WITH_TOP_HISTORY))
    checks.check(seat, "Bookmarks filters by URL in the shared bar", panel_text(("cobalt branch", "other bookmarks"), ("quartz noise",)),
                 action=lambda: press_search(seat, "orchard-route"))
    seat.key("Escape")
    checks.check(seat, "both bookmarks match a host search", panel_text(("cobalt branch", "quartz noise")),
                 action=lambda: press_search(seat, "127.0.0.1"))
    seat.key("a", ("ctrl", "shift"))

    def copied_bookmark_templates(_):
        clipboard = seat.run("wl-paste", "--no-newline")
        expected = {f"[Cobalt Branch]({base}/orchard-route.html)", f"[Quartz Noise]({base}/quartz.html)"}
        return set(clipboard.splitlines()) == expected, clipboard

    checks.check(seat, "the named bookmark template copies both matching links", copied_bookmark_templates,
                 action=lambda: seat.key("j", ("alt", "shift")))
    seat.key("Escape")
    press_search(seat, "orchard-route")
    seat.key("Down")
    checks.check(seat, "Enter opens the bookmark result", page_text("COBALT LANDING"), action=lambda: seat.key("Return"))
    seat.click(*TOP_HISTORY_BUTTON)
    checks.check(seat, "History filters visits in the shared bar", panel_text(("quartz noise",), ("cobalt branch", "orchard amber")),
                 action=lambda: press_search(seat, "Quartz"))
    seat.key("Down")
    menu = checks.check(seat, "Shift+F10 opens the selected History search result menu",
                        panel_text(("copy urls",), bounds=RESULT_MENU),
                        action=lambda: seat.key("F10", ("shift",)))
    if menu is not None:
        def history_copy_clears_search(image):
            clipboard = seat.run("wl-paste", "--no-newline")
            closed, text = panel_text(("today",), ("search sidebar",), TAB_LIST_REGION)(image)
            return closed and clipboard == f"{base}/quartz.html", f"{text}\nclipboard: {clipboard}"

        checks.check(seat, "History menu copies the selected visit and clears search by default",
                     history_copy_clears_search,
                     action=lambda: click_word(seat, menu, RESULT_MENU, "URLs"))
    checks.check(seat, "History search can reopen after closing its result menu",
                 panel_text(("quartz noise",), ("cobalt branch", "orchard amber")),
                 action=lambda: press_search(seat, "Quartz"))
    seat.key("Down")
    checks.check(seat, "Enter opens the chosen history visit", page_text("QUARTZ LANDING"), action=lambda: seat.key("Return"))
    seat.click(*TOP_HISTORY_BUTTON)


def check_panel_query(checks, seat):
    def preview(image):
        visits, sidebar = panel_text(("today", "cobalt branch"))(image)
        same_page, page = page_text("QUARTZ LANDING")(image)
        return visits and same_page, f"{sidebar}\n{page}"

    checks.check(seat, "dot-name previews History without leaving the current page", preview,
                 action=lambda: press_search(seat, ". HiSt"))
    checks.check(seat, "Escape returns to the original Tabs sidebar", panel_text(("pine parent", "orchard amber"), ("today", "search sidebar"), TAB_LIST_REGION),
                 action=lambda: seat.key("Escape"))
    press_search(seat, ". Hist")
    checks.check(seat, "Enter confirms the History panel and clears the query", panel_text(("today", "cobalt branch"), (". hist",), TAB_LIST_REGION),
                 action=lambda: seat.key("Return"))


def type_address(seat, text):
    seat.key("l", CTRL)
    seat.type(text)


def check_address_commands(checks, seat):
    seat.click(*TOP_HISTORY_BUTTON)
    checks.check(seat, "equals prefix shows both default Reddit actions",
                 panel_text(("move tab to panel: reddit", "switch to panel: reddit"), bounds=SUGGESTIONS),
                 action=lambda: type_address(seat, "= ReD"))
    log_path = seat.out / "app.log"
    log_offset = log_path.stat().st_size

    def moved(image):
        listed, sidebar = panel_text(("quartz noise",), ("pine parent", "orchard amber"), TAB_LIST_REGION)(image)
        same_page, heading = page_text("QUARTZ LANDING")(image)
        events = log_path.read_bytes()[log_offset:].decode(errors="replace")
        starts = [line for line in events.splitlines() if "Loading {" in line and "loading: true" in line]
        return listed and same_page and not starts, f"{sidebar}\n{heading}\nload starts: {starts}"

    checks.check(seat, "Move puts the active tab in Reddit without reloading", moved,
                 action=lambda: seat.key("Return"))

    def switch_back():
        type_address(seat, "= Tabs")
        seat.key("Down")
        seat.key("Return")

    checks.check(seat, "Switch to Tabs leaves the moved tab in Reddit",
                 panel_text(("pine parent", "orchard amber"), bounds=TAB_LIST_REGION), action=switch_back)
    checks.check(seat, "a query is applied before switching tab panels",
                 panel_text(("pine parent",), ("orchard amber",), SIDEBAR_SEARCH_RESULTS),
                 action=lambda: press_search(seat, "Pine"))

    def kept(image):
        query = region(image, SIDEBAR_SEARCH_REGION, psm=7)
        hidden, text = panel_text((), ("pine parent", "quartz noise"))(image)
        return "pine" in query and "0" in query and hidden, f"{query}\n{text}"

    checks.check(seat, "same-type switch preserves the query in the Reddit tab panel", kept,
                 action=lambda: seat.click(*sidebar_button(2)))
    checks.check(seat, "default policy clears the query when switching to History",
                 panel_text(("today", "quartz noise"), ("pine 0",), TAB_LIST_REGION), action=lambda: seat.click(*TOP_HISTORY_BUTTON))


def configured_profile(out):
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True)
    prefs.write_text('''"tabs.move_new_tab" = "start"
"search.bar_mode" = "static"
"search.tab_switch" = true
"search.panel_switch" = "any"
"search.menu_trigger" = true
"search.input_timeout" = 0
"mouse.scrollThroughTabs" = "panel"
"mouse.scrollThroughTabsCyclic" = true
"search.bookmarks_shortcut" = "Ctrl+B"
"search.history_shortcut" = "Ctrl+H"
"omnibox.switch_to_panel_prefix" = "sw"
"omnibox.move_to_panel_prefix" = "mv"
''' + BOOKMARK_FIXTURE_PREF + TOP_HISTORY_PREF)


def check_configured_search(checks, seat, base):
    bar = panel_text(("search sidebar",), bounds=SIDEBAR_SEARCH_REGION)
    checks.check(seat, "static preference shows the search bar before any shortcut", bar)
    navigate(seat, f"{base}/amber.html")
    checks.check(seat, "configured profile loads the local page", page_text("AMBER LANDING"))
    seat.key("d", CTRL)

    def filter_tab():
        press_search(seat, "Orchard")
        seat.key("Return")

    def query_kept(image):
        query = region(image, SIDEBAR_SEARCH_REGION, psm=7)
        match, rows = panel_text(("orchard amber",))(image)
        return "orchard" in query and "1" in query and match, f"{query}\n{rows}"

    checks.check(seat, "searchTabSwitch true keeps the query after Enter", query_kept, action=filter_tab)
    menu = checks.check(seat, "configured search opens the menu for its tab result",
                        panel_text(("copy url",), bounds=RESULT_MENU), action=lambda: seat.key("F10", ("shift",)))

    def copied_and_kept(image):
        still_searching, text = query_kept(image)
        clipboard = seat.run("wl-paste", "--no-newline")
        return still_searching and clipboard == f"{base}/amber.html", f"{text}\nclipboard: {clipboard}"

    checks.check(seat, "searchMenuTrig true retains search after copying the result URL", copied_and_kept,
                 action=lambda: click_word(seat, menu, RESULT_MENU, "URL"))

    def kept_in_history(image):
        kept, text = query_kept(image)
        header = region(image, HISTORY_SEARCH_HEADER, psm=7)
        return kept and "today" in header, f"{header}\n{text}"

    checks.check(seat, "any panel policy retains the query when switching to History", kept_in_history,
                 action=lambda: seat.click(*TOP_HISTORY_BUTTON))
    seat.click(*TOP_HISTORY_BUTTON)
    seat.click(*SIDEBAR_SEARCH_CLICK)
    checks.check(seat, "configured Bookmarks shortcut searches the alternate panel",
                 panel_text(("other bookmarks", "orchard amber")), action=lambda: seat.key("b", CTRL))
    checks.check(seat, "configured History shortcut searches the alternate panel",
                 kept_in_history, action=lambda: seat.key("h", CTRL))
    checks.check(seat, "Escape restores Tabs but leaves the static bar visible", bar,
                 action=lambda: seat.key("Escape"))
    checks.check(seat, "configured switch prefix offers only the requested action",
                 panel_text(("switch to panel: youtube",), ("move tab to panel",), SUGGESTIONS),
                 action=lambda: type_address(seat, "= sw you"))


def check_filtered_wheel(checks, seat, base):
    seat.key("Escape")
    seat.key("t", CTRL)
    navigate(seat, f"{base}/orchard-route.html")
    checks.check(seat, "second matching tab loads", page_text("COBALT LANDING"))
    seat.key("t", CTRL)
    navigate(seat, f"{base}/quartz.html")
    checks.check(seat, "nonmatching active tab loads", page_text("QUARTZ LANDING"))
    checks.check(seat, "wheel filter excludes the active noise tab",
                 panel_text(("cobalt branch", "orchard amber"), ("quartz noise",)),
                 action=lambda: press_search(seat, "Orchard"))
    seat.move(SIDEBAR_WIDTH // 2, SEARCH_BOTTOM + 3 * TAB_PITCH)
    checks.check(seat, "wheel activates the first filtered tab", page_text("COBALT LANDING"),
                 action=lambda: seat.scroll(1))
    checks.check(seat, "wheel advances to the other match without activating noise", page_text("AMBER LANDING"),
                 action=lambda: seat.scroll(1))


KEYED_BOOKMARKS_PROFILE = '''
"search.bookmarks_shortcut" = "Ctrl+B"
"shortcuts.switch_to_panel_0" = "alt-shift-p"
"shortcuts.switch_to_panel_1" = "alt-shift-u"
"shortcuts.switch_to_panel_2" = "alt-shift-y"
"shortcuts.open_bookmarks_sub_panel" = "alt-shift-b"
[panel_layout]
next_id = 83

[[panel_layout.panels]]
id = 0
name = "Tabs"
linked_bookmark_folder = 4

[[panel_layout.auxiliary]]
id = 81
kind = "bookmarks"
name = "Northern Archive"
icon = "books"
color = "toolbar"
root = 4

[[panel_layout.auxiliary]]
id = 82
kind = "bookmarks"
name = "Southern Archive"
icon = "books"
color = "toolbar"
root = 5
'''


def keyed_bookmarks_profile(out, base):
    prefs = out / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True)
    prefs.write_text(KEYED_BOOKMARKS_PROFILE)
    store = out / "data/browser/bookmarks.json"
    store.parent.mkdir(parents=True)
    nodes = [
        (1, "folder", "Bookmarks Toolbar", None, 0, None),
        (2, "folder", "Bookmarks Menu", None, 1, None),
        (3, "folder", "Other Bookmarks", None, 2, None),
        (4, "folder", "Cold Folder", 3, 0, None),
        (5, "folder", "Warm Folder", 3, 1, None),
        (6, "bookmark", "Arctic Orchid", 4, 0, f"{base}/pine.html"),
        (7, "bookmark", "Pacific Orchid", 5, 0, f"{base}/amber.html"),
    ]
    payload = [dict(id=id, kind=kind, title=title, parent=parent, index=index, url=url, added=0)
               for id, kind, title, parent, index, url in nodes]
    store.write_text(json.dumps(dict(next_id=8, nodes=payload)))


def check_keyed_bookmark_search(checks, seat):
    cold = panel_text(("arctic orchid",), ("pacific orchid",))
    warm = panel_text(("pacific orchid",), ("arctic orchid",))
    alt_shift = ("alt", "shift")
    seat.key("u", alt_shift)
    checks.check(seat, "search stays inside the first named bookmark root", cold,
                 action=lambda: press_search(seat, "Orchid"))
    checks.check(seat, "switching bookmark panels retains the query and uses the next root", warm,
                 action=lambda: seat.key("y", alt_shift))
    checks.check(seat, "switching back restores the first bookmark root", cold,
                 action=lambda: seat.key("u", alt_shift))
    seat.click(*SIDEBAR_SEARCH_CLICK)
    checks.check(seat, "alternate bookmark shortcut previews the second named root", warm,
                 action=lambda: seat.key("b", CTRL))
    checks.check(seat, "Alt+R restores the original named bookmark root when nothing is selected",
                 panel_text(("arctic orchid",), ("pacific orchid",), TAB_LIST_REGION),
                 action=lambda: seat.key("r", ("alt",)))
    seat.key("p", alt_shift)
    checks.check(seat, "bookmark subpanel shortcut opens the tab panel's linked folder",
                 panel_text(("cold folder", "arctic orchid"), ("pacific orchid",), TAB_LIST_REGION),
                 action=lambda: seat.key("b", alt_shift))
    checks.check(seat, "a second subpanel shortcut walks toward the root without closing",
                 panel_text(("other bookmarks", "cold folder", "warm folder"), bounds=TAB_LIST_REGION),
                 action=lambda: seat.key("b", alt_shift))


def check_search_disabled(checks, seat, base):
    navigate(seat, f"{base}/pine.html")
    checks.check(seat, "disabled-search profile loads the fixture", page_text("PINE LANDING"))
    checks.check(seat, "none preference leaves the sidebar unchanged on Ctrl+Shift+F",
                 panel_text(("pine parent",), ("search sidebar", "orchard"), TAB_LIST_REGION),
                 action=lambda: press_search(seat, "Orchard"))


def run_checks(checks, binary, out, base):
    # Keep the independent title match before Pine's retained ancestor in this fixture.
    preferences = out / "config/browser/prefs.toml"
    preferences.parent.mkdir(parents=True)
    preferences.write_text('''"tabs.move_new_tab" = "start"
"shortcuts.copy_tmplt_1" = "alt-shift-j"
"menu.tab_layout" = '["copy_titles"]'
''' + BOOKMARK_FIXTURE_PREF + TOP_HISTORY_PREF)
    with start_browser(binary, out) as seat:
        seat.wait_for_window("browser")
        seed_tabs(checks, seat, base)
        check_tree(checks, seat)
        check_result_menu(checks, seat)
        seat.key("Escape")
        seat.key("Escape")
        check_bookmarks_and_history(checks, seat, base)
        check_panel_query(checks, seat)
        check_address_commands(checks, seat)
    configured = out / "configured"
    configured_profile(configured)
    with start_browser(binary, configured) as seat:
        seat.wait_for_window("browser")
        check_configured_search(checks, seat, base)
        check_filtered_wheel(checks, seat, base)
    keyed = out / "keyed-bookmarks"
    keyed_bookmarks_profile(keyed, base)
    with start_browser(binary, keyed) as seat:
        seat.wait_for_window("browser")
        check_keyed_bookmark_search(checks, seat)
    disabled = out / "disabled"
    prefs = disabled / "config/browser/prefs.toml"
    prefs.parent.mkdir(parents=True)
    prefs.write_text('"search.bar_mode" = "none"\n')
    with start_browser(binary, disabled) as seat:
        seat.wait_for_window("browser")
        check_search_disabled(checks, seat, base)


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
    with tempfile.TemporaryDirectory(prefix="browser-search-fixtures-") as directory:
        root = Path(directory)
        write_fixtures(root)
        server = serve_fixtures(root)
        base = f"http://127.0.0.1:{server.server_address[1]}"
        try:
            run_checks(checks, args.binary.resolve(), out, base)
        finally:
            server.shutdown()
            server.server_close()
            (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    passed = sum(row["ok"] for row in checks.results)
    total = len(checks.results)
    print(f"{passed}/{total} passed")
    raise SystemExit(0 if total and passed == total else 1)


if __name__ == "__main__":
    main()
