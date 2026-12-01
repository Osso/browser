"""Check bookmarks with a private cage + nested niri seat and an empty profile.

From scripts/: python bookmarks_check.py OUT_DIR [--target-dir CARGO_TARGET_DIR]
Build with: cargo build --bin browser --example vpointer
"""

import argparse
from datetime import datetime
import json
import tomllib
import os
from pathlib import Path
import tempfile
import time

from PIL import Image

from history_check import Checks, click_word, enlarged_crop, navigate, read_log, region, tab_for_url
from layout import (
    BOOKMARK_ROWS, BOOKMARK_STAR, BOOKMARK_STAR_REGION, BOOKMARKS_BUTTON,
    MENU_WIDTH, PANEL_REDDIT, PANEL_TABS, ROOT, SCREEN_HEIGHT, SIDEBAR_WIDTH,
    BOOKMARK_POPUP_MAX_HEIGHT, bookmark_menu_item, bookmark_popup as popup_anchor, page_crop,
)
import seat as private_seat

PAGE = page_crop(0, 0, 650, 340)
CONTAINERS = '''[[container]]
id = "zed"
name = "Zebra"
color = "green"
icon = "fingerprint"

[[container]]
id = "alpha"
name = "Alpha"
color = "blue"
icon = "fingerprint"
'''


def bookmark_popup(anchor, *, editor=False):
    left, top, right, _ = popup_anchor(anchor, editor=editor)
    return left, top, right, min(SCREEN_HEIGHT, top + BOOKMARK_POPUP_MAX_HEIGHT - 8)


class BookmarkChecks(Checks):
    def check(self, seat, name, observe, *, action=None, timeout=10):
        image = super().check(seat, name, observe, action=action, timeout=timeout)
        assert self.results[-1]["ok"], f"{name}: {image}"
        return image


def point_for(seat, image, bounds, word):
    with tempfile.TemporaryDirectory() as temp:
        crop = Path(temp) / "crop.png"
        enlarged_crop(image, bounds).save(crop)
        point = seat.find_text(crop, word)
    assert point is not None, f"OCR did not locate {word!r} in {image}"
    return bounds[0] + point[0] // 3, bounds[1] + point[1] // 3


def snapshot_path(seat):
    return seat.out / "data/browser/bookmarks.json"


def snapshot(seat):
    path = snapshot_path(seat)
    return json.loads(path.read_text())["nodes"] if path.exists() else []


def node(seat, title):
    return next((row for row in snapshot(seat) if row["title"] == title), {})


def panel_text(*wanted, absent=()):
    def observe(image):
        text = region(image, BOOKMARK_ROWS)
        return all(label in text for label in wanted) and not any(label in text for label in absent), text
    return observe


def popup_text(bounds, *wanted, absent=()):
    def observe(image):
        text = region(image, bounds)
        compact = "".join(text.split())
        has = lambda label: "".join(label.split()) in compact
        return all(map(has, wanted)) and not any(map(has, absent)), text
    return observe


def page_text(marker):
    def observe(image):
        text = region(image, PAGE)
        return marker in text, text
    return observe


def star_color(image):
    with Image.open(image) as screenshot:
        pixels = screenshot.convert("RGB").crop(BOOKMARK_STAR_REGION).tobytes()
        return sum(r < 120 and g > 165 and b > 210
                   for r, g, b in zip(pixels[::3], pixels[1::3], pixels[2::3]))


def verify_bookmarked(seat, birch):
    def observe(image):
        entry = node(seat, "Birch Grove")
        other = node(seat, "Other Bookmarks")
        filled = star_color(image)
        ok = entry.get("url") == birch and entry.get("parent") == other.get("id") and filled >= 16
        return ok, f"entry={entry}; filled star pixels={filled}"
    return observe


def opens_tab(seat, target, marker, old, offset):
    def observe(image):
        text = region(image, PAGE)
        new = tab_for_url(seat, target, offset)
        return new is not None and new != old and marker in text, f"old={old} new={new}; {text}"
    return observe


def check_save_picker(checks, seat, action, anchor=BOOKMARK_STAR):
    bounds = bookmark_popup(anchor, editor=True)
    checks.check(seat, "save asks for a bookmark folder",
                 popup_text(bounds, "save tabs as bookmarks", "other bookmarks"), action=action)
    seat.key("Return")


def check_open(checks, seat, panel, birch, cedar):
    old = tab_for_url(seat, birch)
    navigate(seat, cedar)
    checks.check(seat, "different page is visible", page_text("landing three"))
    active = tab_for_url(seat, cedar)
    offset = len(read_log(seat))
    checks.check(seat, "middle-click loads a new background tab", opens_tab(seat, birch, "landing three", old, offset),
                 action=lambda: click_word(seat, panel, BOOKMARK_ROWS, "Birch", button="middle"))
    offset = len(read_log(seat))

    def reused(image):
        tab = tab_for_url(seat, birch, offset)
        visible, text = page_text("landing two")(image)
        return bool(active and tab == active and visible), f"active={active} navigated={tab}; {text}"

    checks.check(seat, "left-click reuses the active tab", reused,
                 action=lambda: click_word(seat, panel, BOOKMARK_ROWS, "Birch"))


def check_folder(checks, seat, panel):
    anchor = point_for(seat, panel, BOOKMARK_ROWS, "Other")
    menu_bounds = bookmark_popup(anchor)
    menu = checks.check(seat, "folder context menu offers Create folder", popup_text(menu_bounds, "create folder"),
                        action=lambda: seat.click(*anchor, button="right"))
    checks.check(seat, "folder editor shows its title field", popup_text(bookmark_popup(anchor, editor=True), "create folder", "title"),
                 action=lambda: click_word(seat, menu, menu_bounds, "folder"))

    def save_folder():
        seat.type("Research")
        seat.key("Return")

    created = checks.check(seat, "create folder updates the tree", panel_text("research", "birch grove"),
                           action=save_folder)
    source = point_for(seat, created, BOOKMARK_ROWS, "Birch")
    target = point_for(seat, created, BOOKMARK_ROWS, "Research")

    def moved(image):
        entry, folder = node(seat, "Birch Grove"), node(seat, "Research")
        text = region(image, BOOKMARK_ROWS)
        folder_position = text.find("research")
        bookmark_position = text.find("birch grove")
        frame_updated = 0 <= folder_position < bookmark_position and text.count("birch grove") == 1
        correct_parent = entry and folder and entry["parent"] == folder["id"]
        return bool(correct_parent and frame_updated), f"{entry}; {folder}; {text}"

    moved_image = checks.check(seat, "drag moves the bookmark into the folder", moved,
                               action=lambda: seat.drag(source, target))
    folded = checks.check(seat, "fold hides the child", panel_text("research", absent=("birch grove",)),
                          action=lambda: click_word(seat, moved_image, BOOKMARK_ROWS, "Research"))
    return checks.check(seat, "unfold restores the child", panel_text("research", "birch grove"),
                        action=lambda: click_word(seat, folded, BOOKMARK_ROWS, "Research"))


def open_menu_bottom(seat, anchor):
    seat.click(*anchor, button="right")
    seat.move(*bookmark_menu_item(bookmark_popup(anchor), 2))
    time.sleep(0.25)
    seat.scroll(8)


def check_edit(checks, seat, panel, cedar):
    anchor = point_for(seat, panel, BOOKMARK_ROWS, "Birch")
    menu_bounds = bookmark_popup(anchor)
    menu = checks.check(seat, "bookmark menu offers Edit and Delete", popup_text(menu_bounds, "edit", "delete"),
                        action=lambda: open_menu_bottom(seat, anchor))
    checks.check(seat, "edit bookmark shows title and URL", popup_text(bookmark_popup(anchor, editor=True), "edit bookmark", "title", "url"),
                 action=lambda: click_word(seat, menu, menu_bounds, "Edit"))

    def edit():
        seat.type("Revised")
        seat.key("Tab")
        seat.key("a", ("ctrl",))
        seat.type(cedar)
        seat.key("Return")

    def edited(image):
        entry = node(seat, "Revised")
        text = region(image, BOOKMARK_ROWS)
        filled = star_color(image)
        ok = entry.get("url") == cedar and "revised" in text and "birch grove" not in text and filled == 0
        return ok, f"{entry}; old URL star pixels={filled}; {text}"

    return checks.check(seat, "edit saves the title and URL and clears the old star", edited, action=edit)


def check_container_order(checks, seat, panel, title, expected):
    anchor = point_for(seat, panel, BOOKMARK_ROWS, title)
    bounds = bookmark_popup(anchor)
    checks.check(seat, f"{title} offers Open in", popup_text(bounds, "open in"),
                 action=lambda: seat.click(*anchor, button="right"))
    destinations = checks.check(seat, f"{title} offers named containers",
                                popup_text(bounds, "new window", "container"),
                                action=lambda: seat.click(*bookmark_menu_item(bounds, 0)))

    def in_order(image):
        text = region(image, bounds)
        first, second = (text.find(name) for name in expected)
        return 0 <= first < second, text

    checks.check(seat, f"bookmark container order is {' then '.join(expected)}", in_order,
                 action=lambda: click_word(seat, destinations, bounds, "Container"))
    seat.key("Escape")


def check_first_seat(checks, seat, birch, cedar):
    checks.check(seat, "fixture opens with an outline star", lambda image: (
        page_text("landing two")(image)[0] and star_color(image) == 0, f"star pixels={star_color(image)}"),
        action=lambda: navigate(seat, birch))
    seat.move(*BOOKMARK_STAR)
    check_save_picker(checks, seat, lambda: seat.key("d", ("ctrl",)))
    checks.check(seat, "Ctrl+D saves to the chosen folder and fills the star", verify_bookmarked(seat, birch))
    editor_bounds = bookmark_popup(BOOKMARK_STAR, editor=True)
    checks.check(seat, "filled toolbar star opens the editor",
                 popup_text(editor_bounds, "edit bookmark", "title", "url"),
                 action=lambda: seat.click(*BOOKMARK_STAR))
    checks.check(seat, "Escape dismisses the editor",
                 popup_text(editor_bounds, absent=("edit bookmark", "save")),
                 action=lambda: seat.key("Escape"))
    panel = checks.check(seat, "Bookmarks panel lists the saved page and Firefox roots",
                         panel_text("bookmarks toolbar", "bookmarks menu", "other bookmarks", "birch grove"),
                         action=lambda: seat.click(*BOOKMARKS_BUTTON))
    check_container_order(checks, seat, panel, "Birch", ("zebra", "alpha"))
    check_open(checks, seat, panel, birch, cedar)
    moved = check_folder(checks, seat, panel)
    revised = check_edit(checks, seat, moved, cedar)
    checks.check(seat, "closing the Research folder hides its child before restart",
                 panel_text("research", absent=("revised",)),
                 action=lambda: click_word(seat, revised, BOOKMARK_ROWS, "Research"))


def check_restart(checks, seat, before, cedar):
    def restored(image):
        text = region(image, BOOKMARK_ROWS)
        entry, folder = node(seat, "Revised"), node(seat, "Research")
        intact = snapshot_path(seat).read_bytes() == before and entry.get("parent") == folder.get("id")
        return intact and entry.get("url") == cedar and "revised" not in text and "research" in text, f"{entry}; {folder}; {text}"

    folded = checks.check(seat, "restart restores the snapshot and keeps the Research folder folded", restored,
                          action=lambda: seat.click(*BOOKMARKS_BUTTON))
    panel = checks.check(seat, "reopened folder shows its saved child", panel_text("research", "revised"),
                         action=lambda: click_word(seat, folded, BOOKMARK_ROWS, "Research"))
    checks.check(seat, "the edited bookmark opens the new URL and fills the star", lambda image: (
        page_text("landing three")(image)[0] and star_color(image) >= 16,
        f"star pixels={star_color(image)}"), action=lambda: click_word(seat, panel, BOOKMARK_ROWS, "Revised"))
    anchor = point_for(seat, panel, BOOKMARK_ROWS, "Revised")
    menu_bounds = bookmark_popup(anchor)
    menu = checks.check(seat, "restored bookmark can be deleted", popup_text(menu_bounds, "delete"),
                        action=lambda: open_menu_bottom(seat, anchor))

    def deleted(image):
        text = region(image, BOOKMARK_ROWS)
        ok = not node(seat, "Revised") and "revised" not in text and star_color(image) == 0
        return ok, f"remaining nodes={snapshot(seat)}; star pixels={star_color(image)}; {text}"

    before = node(seat, "Revised").copy()
    removal = checks.check(seat, "Delete removes the row from disk and clears the star", deleted,
                           action=lambda: click_word(seat, menu, menu_bounds, "Delete"))
    notice = (0, SCREEN_HEIGHT - 110, SIDEBAR_WIDTH, SCREEN_HEIGHT)
    assert "undo" in region(removal, notice)
    checks.check(seat, "Undo restores the same bookmark and folder position",
                 lambda _: (node(seat, "Revised") == before, str(node(seat, "Revised"))),
                 action=lambda: click_word(seat, removal, notice, "Undo"))
    open_menu_bottom(seat, anchor)
    menu = checks.check(seat, "restored row is available for normal deletion", popup_text(menu_bounds, "delete"))
    checks.check(seat, "Delete again clears the restored bookmark", deleted,
                 action=lambda: click_word(seat, menu, menu_bounds, "Delete"))


def check_cached_icon(checks, seat, icon_url, birch):
    seat.click(*PANEL_TABS)
    offset = len(read_log(seat))

    def loaded(image):
        tab = tab_for_url(seat, icon_url, offset)
        favicon = f"Favicon {{ tab: {tab}, present: true }}" in read_log(seat)[offset:]
        seen = region(image, PAGE)
        return favicon and "middle click link" in seen, f"tab={tab}, favicon={favicon}; {seen}"

    checks.check(seat, "icon fixture loads with a WebKit favicon", loaded,
                 action=lambda: navigate(seat, icon_url))
    check_save_picker(checks, seat, lambda: seat.click(*BOOKMARK_STAR))
    checks.check(seat, "save favicon page without opening the bookmarks panel",
                 lambda _: (node(seat, "Link probe").get("url") == icon_url, str(snapshot(seat))))
    checks.check(seat, "navigate away before querying the favicon database", page_text("landing two"),
                 action=lambda: navigate(seat, birch))
    offset = len(read_log(seat))

    def restored(image):
        found = f'BookmarkIcon {{ url: "{icon_url}" }}' in read_log(seat)[offset:]
        with Image.open(image) as screenshot:
            rows = screenshot.convert("RGB").crop(BOOKMARK_ROWS).tobytes()
        red = sum(r > 95 and r > 2 * g and r > 2 * b
                  for r, g, b in zip(rows[::3], rows[1::3], rows[2::3]))
        text = region(image, BOOKMARK_ROWS)
        return found and red >= 30 and "link probe" in text, f"DB hit={found}; red pixels={red}; {text}"

    return checks.check(seat, "sidebar paints a favicon recovered from the WebKit database", restored,
                        action=lambda: seat.click(*BOOKMARKS_BUTTON))


def check_creation_and_sort(checks, seat, panel, cedar):
    anchor = point_for(seat, panel, BOOKMARK_ROWS, "Other")
    bounds = bookmark_popup(anchor)
    seat.click(*anchor, button="right")
    menu = checks.check(seat, "context menu offers bookmark and separator creation", popup_text(bounds, "create bookmark", "create separator"))
    seat.click(*point_for(seat, menu, bounds, "bookmark"))
    checks.check(seat, "create bookmark editor opens", popup_text(bookmark_popup(anchor, editor=True), "create bookmark", "title", "url"))

    def create():
        seat.type("Aardvark")
        seat.key("Tab")
        seat.type(cedar)
        seat.key("Return")

    panel = checks.check(seat, "bookmark editor creates a new URL", panel_text("aardvark", "link probe"), action=create)
    assert node(seat, "Aardvark")["url"] == cedar
    seat.click(*anchor, button="right")
    menu = checks.check(seat, "sort is available on the parent folder", popup_text(bounds, "sort"))
    sort = checks.check(seat, "sort submenu offers title, URL and time", popup_text(bounds, "title", "url", "oldest first"),
                        action=lambda: click_word(seat, menu, bounds, "Sort"))

    def sorted_by_title(image):
        text = region(image, BOOKMARK_ROWS)
        titles = ["research", "aardvark", "link probe"]
        positions = [text.find(title) for title in titles]
        indices = [node(seat, title)["index"] for title in ["Research", "Aardvark", "Link probe"]]
        return positions == sorted(positions) and all(p >= 0 for p in positions) and indices == [0, 1, 2], f"{indices}; {text}"

    first_sort_row = point_for(seat, sort, bounds, "Title")
    panel = checks.check(seat, "sorting changes visible and persisted sibling order", sorted_by_title,
                         action=lambda: seat.click(*first_sort_row))
    menu = checks.check(seat, "sorted folder still offers Create separator", popup_text(bounds, "create separator"),
                        action=lambda: seat.click(*anchor, button="right"))

    def separator(image):
        rows = [entry for entry in snapshot(seat) if entry["kind"] == "separator"]
        saved = len(rows) == 1 and rows[0]["parent"] == node(seat, "Other Bookmarks")["id"]
        text = region(image, BOOKMARK_ROWS)
        closed = "aardvark" in text and "create separator" not in text
        return saved and closed, f"{rows}; {text}"

    return checks.check(seat, "Create separator saves a separator in the folder", separator,
                        action=lambda: click_word(seat, menu, bounds, "separator"))


def check_open_in_panel(checks, seat, panel, cedar):
    anchor = point_for(seat, panel, BOOKMARK_ROWS, "Aardvark")
    bounds = bookmark_popup(anchor)
    seat.click(*anchor, button="right")
    checks.check(seat, "bookmark offers Open in", popup_text(bounds, "open in"))
    destinations = checks.check(seat, "Open in offers panels, windows, and named containers",
                                popup_text(bounds, "panel", "new window", "container"),
                                action=lambda: seat.click(*bookmark_menu_item(bounds, 0)))
    panels = checks.check(seat, "Panel submenu lists actual tab panels", popup_text(bounds, "tabs", "reddit", "youtube", "globalcomix"),
                          action=lambda: click_word(seat, destinations, bounds, "Panel"))
    offset = len(read_log(seat))
    checks.check(seat, "Open in Reddit loads the URL without replacing the active page", opens_tab(seat, cedar, "landing two", None, offset),
                 action=lambda: click_word(seat, panels, bounds, "Reddit"))
    checks.check(seat, "the opened tab is in Reddit", panel_text("cedar meadow", absent=("bookmarks toolbar",)),
                 action=lambda: seat.click(*PANEL_REDDIT))


def seed_tab_branch(profile, birch, cedar, alpine):
    path = profile / "data/browser/session.json"
    path.parent.mkdir(parents=True)
    window = {
        "active_panel": "tabs", "active_tab": 10,
        "panels": [{"id": "tabs", "active_tab": 10}],
        "tabs": [
            {"id": 10, "panel": "tabs", "title": "Birch Grove", "url": birch},
            {"id": 11, "panel": "tabs", "parent": 10, "title": "Cedar Meadow", "url": cedar},
            {"id": 12, "panel": "tabs", "title": "Alpine Final", "url": alpine,
             "pinned": True, "custom_title": "Pinned Research", "color": 0x116699, "container": "work"},
        ],
    }
    path.write_text(json.dumps({"windows": [window]}))
    settings = profile / "config/browser"
    settings.mkdir(parents=True)
    (settings / "containers.toml").write_text(
        '[[container]]\nid="work"\nname="Work"\ncolor="orange"\nicon="briefcase"\n')
    (settings / "prefs.toml").write_text('"mouse.navBookmarksPanelMidClickAction" = "convert"\n')


def saved_layout(seat):
    path = seat.out / "config/browser/prefs.toml"
    return tomllib.loads(path.read_text()).get("panel_layout", {}) if path.exists() else {}


def assert_saved_branch(seat, birch, cedar):
    def observed(_):
        tree = snapshot(seat)
        panel = node(seat, "Tabs")
        branches = [n for n in tree if n["title"] == "Birch Grove"]
        parent = next((n for n in branches if n["kind"] == "folder"), {})
        page = next((n for n in branches if n["kind"] == "bookmark"), {})
        child = node(seat, "Cedar Meadow")
        linked = any(p.get("linked_bookmark_folder") == panel.get("id") for p in saved_layout(seat).get("panels", []))
        ok = bool(panel and parent.get("parent") == panel["id"] and linked)
        ok = ok and page.get("url") == birch and page.get("parent") == parent["id"] and page.get("index") == 0
        ok = ok and child.get("url") == cedar and child.get("parent") == parent["id"] and child.get("index") == 1
        return ok, f"linked={linked}; panel={panel}; branch={parent}; page={page}; child={child}"
    return observed


def save_tab_panel_branch(checks, seat, birch, cedar):
    left, top = PANEL_TABS
    bounds = (left + 3, top + 3, left + MENU_WIDTH - 3, top + 490)
    menu = checks.check(seat, "tab panel menu offers save, restore, and convert",
                         popup_text(bounds, "save panel in bookmarks", "restore from bookmarks", "convert to bookmarks"),
                         action=lambda: seat.click(*PANEL_TABS, button="right"))
    save = point_for(seat, menu, bounds, "Save")
    checks.check(seat, "saving an unlinked panel asks for its parent folder",
                 popup_text(bookmark_popup(save, editor=True), "save panel in bookmarks", "other bookmarks"),
                 action=lambda: seat.click(*save))
    checks.check(seat, "panel save persists a linked folder with parent and child pages in order",
                 assert_saved_branch(seat, birch, cedar), action=lambda: seat.key("Return"))
    return bounds


def restore_converted_panel(checks, seat, birch, cedar, alpine):
    context = (SIDEBAR_WIDTH // 2, SCREEN_HEIGHT // 2)
    bounds = bookmark_popup(context)
    menu = checks.check(seat, "bookmark panel offers a recent view and reverse conversion",
                 popup_text(bounds, "switch to recent view", "convert to tabs panel"),
                 action=lambda: seat.click(*context, button="right"))
    month = datetime.now().strftime("%B, %Y").lower()
    checks.check(seat, "recent view groups child pages by month and keeps the linked root",
                 panel_text(month, "birch grove", "cedar meadow", absent=("other bookmarks",)),
                 action=lambda: click_word(seat, menu, bounds, "Switch"))
    menu = checks.check(seat, "recent panel menu offers the tree view and conversion",
                 popup_text(bounds, "switch to tree view", "convert to tabs panel"),
                 action=lambda: seat.click(*context, button="right"))

    def restored(image):
        path = seat.out / "data/browser/session.json"
        tabs = json.loads(path.read_text())["windows"][0]["tabs"]
        parent = next((tab for tab in tabs if tab.get("url") == birch), {})
        child = next((tab for tab in tabs if tab.get("url") == cedar), {})
        pinned = next((tab for tab in tabs if tab.get("url") == alpine), {})
        linked = node(seat, "Tabs")["id"]
        model = saved_layout(seat)
        exists = any(p.get("linked_bookmark_folder") == linked for p in model.get("panels", []))
        tree_ok = bool(parent and child and child.get("parent") == parent["id"])
        visible = panel_text("birch grove", "cedar meadow", absent=(month,))(image)[0]
        pin_ok = all(pinned.get(key) == value for key, value in {
            "pinned": True, "custom_title": "Pinned Research", "color": 0x116699, "container": "work"
        }.items())
        return exists and tree_ok and pin_ok and not model.get("auxiliary") and visible, f"parent={parent}; child={child}; pin={pinned}; layout={model}"

    seat.key("Escape")
    checks.check(seat, "middle-click restores the conversion, hierarchy, pin, color, and container", restored,
                 action=lambda: seat.click(*PANEL_TABS, button="middle"))


def check_restore_reuses_tabs(checks, seat, urls, bounds):
    path = seat.out / "data/browser/session.json"

    def restored_ids():
        tabs = json.loads(path.read_text())["windows"][0]["tabs"]
        return sorted((tab["url"], tab["id"]) for tab in tabs if tab["url"] in urls)

    before = restored_ids()
    assert len(before) == len(urls), before
    menu = checks.check(seat, "converted Tabs panel retains Restore from bookmarks",
                       popup_text(bounds, "restore from bookmarks"),
                       action=lambda: seat.click(*PANEL_TABS, button="right"))

    def unchanged(image):
        actual = restored_ids()
        closed = popup_text(bounds, absent=("restore from bookmarks",))(image)[0]
        return closed and actual == before, f"before={before}; after={actual}"

    checks.check(seat, "restore reuses the three matching open tabs", unchanged,
                 action=lambda: click_word(seat, menu, bounds, "Restore"))


def check_panel_round_trip(checks, seat, birch, cedar, alpine):
    checks.check(seat, "private fixture restores a parent and child tab", panel_text("birch grove", "cedar meadow"))
    bounds = save_tab_panel_branch(checks, seat, birch, cedar)
    checks.check(seat, "the bookmark subpanel opens the active tab panel's linked folder",
                 panel_text("tabs", "birch grove", "cedar meadow", absent=("other bookmarks",)),
                 action=lambda: seat.click(*BOOKMARKS_BUTTON))
    menu = checks.check(seat, "linked tab panel continues to offer conversion",
                         popup_text(bounds, "convert to bookmarks"),
                         action=lambda: seat.click(*PANEL_TABS, button="right"))

    def converted(image):
        panel = node(seat, "Tabs")
        aux = saved_layout(seat).get("auxiliary", [])
        model_ok = any(p.get("root") == panel["id"] and p.get("auto_convert") for p in aux)
        visible, text = panel_text("birch grove", "cedar meadow", absent=("other bookmarks",))(image)
        return model_ok and visible, f"auxiliary={aux}; {text}"

    checks.check(seat, "tab panel converts to a rooted bookmark instance", converted,
                 action=lambda: click_word(seat, menu, bounds, "Convert"))
    restore_converted_panel(checks, seat, birch, cedar, alpine)
    check_restore_reuses_tabs(checks, seat, {birch, cedar, alpine}, bounds)


def seed_single_panel(profile):
    settings = profile / "config/browser"
    settings.mkdir(parents=True)
    (settings / "prefs.toml").write_text(
        '[panel_layout]\nnext_id = 1\n[[panel_layout.panels]]\nid = 0\nname = "Tabs"\nlinked_bookmark_folder = 3\n')


def check_single_panel_conversion(checks, seat):
    checks.check(seat, "the single-panel browser opens", panel_text("new tab"), timeout=25)
    left, top = PANEL_TABS
    bounds = (left + 3, top + 3, left + MENU_WIDTH - 3, top + 490)
    menu = checks.check(seat, "the last Tabs panel offers conversion", popup_text(bounds, "convert to bookmarks"),
                        action=lambda: seat.click(*PANEL_TABS, button="right"))

    def converted(_):
        model = saved_layout(seat)
        panels = model.get("panels", [])
        auxiliary = model.get("auxiliary", [])
        replacement = len(panels) == 1 and panels[0]["id"] == 1
        converted = len(auxiliary) == 1 and auxiliary[0]["id"] == 0 and auxiliary[0]["root"] == 3
        return replacement and converted and model.get("nav_order") == [0, 1], repr(model)

    checks.check(seat, "converting the last Tabs panel creates a replacement without moving its slot", converted,
                 action=lambda: click_word(seat, menu, bounds, "Convert"))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("--target-dir", type=Path, default=Path(os.getenv("CARGO_TARGET_DIR", ROOT / "target")))
    args = parser.parse_args()
    out = args.out.resolve()
    if (out / "data").exists() or (out / "config").exists():
        parser.error("OUT_DIR must have no existing browser profile")
    target = args.target_dir.resolve() / "debug"
    private_seat.VPOINTER = target / "examples/vpointer"
    app = [str(target / "browser")]
    env = {"RUST_LOG": "browser=debug,warn"}
    server = private_seat.serve_fixtures()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    birch = f"{base}/history-birch.html"
    cedar = f"{base}/history-cedar.html"
    alpine = f"{base}/history-alpine.html"
    icon_url = f"{base}/links.html"
    checks = BookmarkChecks()
    config = out / "config/browser"
    config.mkdir(parents=True)
    (config / "containers.toml").write_text(CONTAINERS)
    try:
        with private_seat.Seat(app, out, scale=1.0, env=env) as seat:
            checks.check(seat, "browser opens", panel_text("new tab"), timeout=25)
            check_first_seat(checks, seat, birch, cedar)
        before = snapshot_path(seat).read_bytes()
        (out / "before-restart.json").write_bytes(before)
        (out / "first-app.log").write_text(read_log(seat))
        prefs = config / "prefs.toml"
        existing = prefs.read_text() if prefs.exists() else ""
        prefs.write_text('"containers.sort_by_name" = true\n' + existing)
        with private_seat.Seat(app, out, scale=1.0, env=env) as seat:
            checks.check(seat, "restarted browser restores the active page", page_text("landing two"), timeout=25)
            check_restart(checks, seat, before, cedar)
            panel = check_cached_icon(checks, seat, icon_url, birch)
            panel = check_creation_and_sort(checks, seat, panel, cedar)
            check_container_order(checks, seat, panel, "Aardvark", ("alpha", "zebra"))
            check_open_in_panel(checks, seat, panel, cedar)
        round_trip = out / "round-trip"
        seed_tab_branch(round_trip, birch, cedar, alpine)
        with private_seat.Seat(app, round_trip, scale=1.0, env=env) as seat:
            check_panel_round_trip(checks, seat, birch, cedar, alpine)
        single = out / "single-panel"
        seed_single_panel(single)
        with private_seat.Seat(app, single, scale=1.0, env=env) as seat:
            check_single_panel_conversion(checks, seat)
    finally:
        server.shutdown()
        server.server_close()
        (out / "results.json").write_text(json.dumps(checks.results, indent=2))
    print(f"{len(checks.results)}/{len(checks.results)} passed")


if __name__ == "__main__":
    main()
