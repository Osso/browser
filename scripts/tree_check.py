"""Verify tab-tree behavior on the isolated nested-niri seat.

Build the browser and vpointer into CARGO_TARGET_DIR. Run from scripts/:
    python tree_check.py OUT [--case NAME] [--binary PATH]
"""

from contextlib import contextmanager
import time

from layout import SCREEN_HEIGHT, STYLE, TAB_LIST_TOP, TAB_HEIGHT, sidebar_button
from session_check import window_state, wait_until
from sidebar_check import (PARK, PITCH, REDDIT, SIDEBAR, TABS, ctrl_t, main,
                           middle_link, panel_button, require, words)


def settings(**values):
    def value(raw):
        return str(raw).lower() if isinstance(raw, bool) else repr(raw)
    return "\n".join(f'"tabs.{key}" = {value(raw)}' for key, raw in values.items()) + "\n"


def click_link(c):
    def find(image):
        heading = words(image, (SIDEBAR, 45, 1020, 300), factor=1)
        return next(((x + 10, y) for word, x, y in heading if word == "OPEN"), None)
    _, link = c.wait("open-delta-link", find)
    c.seat.click(*link, button="middle")


def default_button_appends(c):
    c.start()
    c.add("Birch")
    _, rows = c.expect_rows("Atlas", "Birch")
    c.seat.click(SIDEBAR // 2, rows["Birch"][1] + PITCH)
    c.navigate("Cedar")
    image, rows = c.expect_rows("Atlas", "Birch", "Cedar")
    c.indent(image, rows, "Cedar", "Atlas", 0)


def button_placement(c):
    c.start()
    c.add("Birch")
    _, rows = c.expect_rows("Atlas", "Birch")
    c.seat.click(SIDEBAR // 2, rows["Birch"][1] + PITCH)
    c.navigate("Cedar")
    image, rows = c.expect_rows("Cedar", "Atlas", "Birch")
    c.indent(image, rows, "Cedar", "Atlas", 0)


def folded_warning(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    c.add("Birch")
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch")
    c.fold("Atlas", rows)
    _, rows = c.expect_rows("Atlas", "Birch")
    c.seat.click(135, rows["Atlas"][1], button="middle")
    c.close_warning("Cancel")
    image, rows = c.expect_rows("Atlas", "Birch", label="cancelled")
    require(c.count(image, TABS) == "3", "cancellation lost the folded child")
    c.seat.click(135, rows["Atlas"][1], button="middle")
    c.close_warning("Close", "tabs")
    image, _ = c.expect_rows("Birch", label="confirmed")
    require(c.count(image, TABS) == "1", "confirmation did not remove the folded child")


def auto_fold_and_expand(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    c.add("Birch")
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch")
    c.child("Birch", "Maple", rows)
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch", "Maple")
    c.fold("Atlas", rows)
    _, rows = c.expect_rows("Atlas", "Birch", "Maple")
    c.select("Atlas", rows)
    c.expect_rows("Atlas", "Cedar", "Birch", label="expanded-atlas-folded-birch")


def background_expands_parent(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Atlas", "Cedar")
    c.select("Atlas", rows)
    c.fold("Atlas", rows)
    c.expect_rows("Atlas")
    click_link(c)
    image, rows = c.expect_rows("Atlas", "Cedar", "Delta")
    c.indent(image, rows, "Delta", "Atlas", STYLE["INDENT"])
    c.page("Atlas")


def group_on_close(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    _, rows = c.expect_rows("Atlas", "Cedar")
    c.select("Atlas", rows)
    c.seat.click(135, rows["Atlas"][1], button="middle")
    c.seat.move(*PARK)

    def group(image):
        entries = words(image, (SIDEBAR, 45, 900, 300))
        c.observe(image, group_words=entries)
        if not any(word.lower().strip(".:") == "group" for word, _, _ in entries):
            return None
        return next(((x + 7, y) for word, x, y in entries if word == "Cedar"), None)

    _, entry = c.wait("group-with-cedar", group)
    c.seat.click(*entry)
    c.page("Cedar")
    image, rows = c.expect_rows("Atlas", "Cedar")
    c.indent(image, rows, "Cedar", "Atlas", STYLE["INDENT"])


@contextmanager
def held_drag(c, title, rows, *, drop=False):
    y = rows[title][1]
    c.seat.move(140, y)
    c.seat._pointer("down left")
    try:
        c.seat.move(185, y)
        time.sleep(0.3)
        c.seat.move(*PARK)
        time.sleep(0.15)
        yield c.rows(c.snap("held-drag"))
    finally:
        if not drop:
            c.seat.move(*PARK)
        c.seat._pointer("up left")
        c.seat.move(*PARK)


def folded_drag_fixture(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    c.add("Birch")
    _, rows = c.expect_rows("Atlas", "Cedar", "Birch")
    c.fold("Atlas", rows)
    _, rows = c.expect_rows("Atlas", "Birch")
    return rows


def drag_hover(c):
    rows = folded_drag_fixture(c)
    with held_drag(c, "Birch", rows) as dragged_rows:
        y = dragged_rows["Atlas"][1]
        c.seat.move(SIDEBAR * 2 // 3, y)
        c.page("Atlas")
        c.expect_rows("Atlas", "Birch", label="title-hover-keeps-branch-folded")
        c.seat.move(STYLE["DRAG_POINTER_WIDTH"] // 2, y)
        time.sleep(1.0)
        c.seat.move(*PARK)
        c.expect_rows("Atlas", "Cedar", "Birch", label="indent-hover-expanded-branch")
    c.expect_rows("Atlas", "Cedar", "Birch", label="cancelled-drag-keeps-order")


def drag_modifier(c):
    rows = folded_drag_fixture(c)
    with held_drag(c, "Birch", rows) as dragged_rows:
        y = dragged_rows["Atlas"][1]
        started = time.monotonic()
        c.seat.move(STYLE["DRAG_POINTER_WIDTH"] // 2, y)
        c.seat.run("wtype", "-M", "shift", "-s", "200", "-m", "shift")
        early = c.snap("modifier-skip-delay")
        require(time.monotonic() - started < 1.6, "screenshot missed the configured delay")
        require("Cedar" in c.rows(early), "modifier did not reveal Cedar before the delay")
        # A second toggle after the ordinary delay would hide Cedar again.
        time.sleep(1.8)
        c.seat.move(*PARK)
        c.expect_rows("Atlas", "Cedar", "Birch", label="modifier-release-keeps-branch-open")


def page_word(c, word):
    def locate(image):
        entries = words(image, (SIDEBAR, 45, 1020, 300), factor=1)
        c.observe(image, page_words=entries)
        return next(((x + 6, y) for text, x, y in entries if text == word), None)

    _, point = c.wait(f"page-{word}", locate)
    return point


def saved_branch_ids(c, panel):
    def read_branch():
        tabs = {tab["title"]: tab for tab in window_state(c.seat.out)["tabs"]
                if tab["panel"] == panel}
        parent, child = tabs.get("Cedar"), tabs.get("Delta")
        if parent and child and child["parent"] == parent["id"]:
            return parent["id"], child["id"]
        return None

    return wait_until(read_branch, f"session did not record Cedar with child Delta in {panel}")


def panel_drop_start(c):
    c.panel_setup()
    c.add("Cedar")
    _, rows = c.expect_rows("Atlas", "Cedar")
    c.child("Cedar", "Delta", rows)
    _, rows = c.expect_rows("Atlas", "Cedar", "Delta")
    for title in ("Delta", "Cedar"):
        c.select(title, rows)
        c.seat.click(*page_word(c, "Mark"))
        page_word(c, f"Marked{title}")
    c.select("Atlas", rows)
    original_ids = saved_branch_ids(c, "tabs")
    c.drag("Cedar", rows, lambda image, _: panel_button(image, REDDIT))
    image, _ = c.expect_rows("Atlas", label="start-drop-source")
    c.seat.click(*panel_button(image, REDDIT))
    image, rows = c.expect_rows("Cedar", "Delta", "Ember", label="start-drop-target")
    c.indent(image, rows, "Delta", "Cedar", STYLE["INDENT"])
    c.page("Atlas")
    for title in ("Cedar", "Delta"):
        c.select(title, rows)
        page_word(c, f"Marked{title}")
    moved_ids = saved_branch_ids(c, "reddit")
    c.observe(image, source_ids=original_ids, destination_ids=moved_ids)
    require(moved_ids == original_ids, f"branch IDs changed: {original_ids} -> {moved_ids}")


def hover_switches_panel(c):
    c.panel_setup()
    _, rows = c.expect_rows("Atlas")
    with held_drag(c, "Atlas", rows):
        c.seat.move(*panel_button(c.snap("hover-panel-target"), REDDIT))
        c.expect_rows("Ember", label="drag-hover-switched-panel")
        c.page("Ember")
    c.seat.click(*panel_button(c.snap("cancelled-panel-hover"), TABS))
    c.expect_rows("Atlas", label="cancel-did-not-move-atlas")
    c.page("Atlas")


def hidden_panel_drop(c):
    c.start()
    c.add("Birch")
    _, rows = c.expect_rows("Atlas", "Birch")
    c.select("Atlas", rows)
    with held_drag(c, "Birch", rows, drop=True):
        c.seat.move(*sidebar_button(1))

        def menu_entry(image):
            entries = words(image, (0, TAB_LIST_TOP, SIDEBAR, 4 * PITCH))
            c.observe(image, hidden_panel_drag_menu=entries)
            return next(((x + 6, y) for word, x, y in entries if word == "Reddit"), None)

        _, destination = c.wait("drag-hover-opened-hidden-panels", menu_entry)
        c.seat.move(*destination)
        time.sleep(0.15)
    image, _ = c.expect_rows("Atlas", label="hidden-panel-drop-source")
    c.seat.click(*panel_button(image, REDDIT))
    c.expect_rows("Birch", label="hidden-panel-drop-destination")
    c.page("Birch")


def sticky_ancestor(c):
    c.start()
    _, rows = c.expect_rows("Atlas")
    c.child("Atlas", "Cedar", rows)
    for _ in range(SCREEN_HEIGHT // PITCH + 5):
        c.seat.key("t", ("ctrl",))
    c.expect_rows(label="new-tab-revealed-at-end")
    c.seat.move(SIDEBAR // 2, SCREEN_HEIGHT // 2)
    c.seat.scroll(-30)
    _, rows = c.expect_rows("Atlas", "Cedar", label="top-of-long-list")
    c.select("Cedar", rows)
    c.seat.move(SIDEBAR // 2, SCREEN_HEIGHT // 2)
    c.seat.scroll(30)
    def sticky(image):
        heading = words(image, (0, TAB_LIST_TOP, SIDEBAR, TAB_HEIGHT - 3), factor=4, psm=7)
        c.observe(image, sticky_words=heading)
        rows = c.rows(image)
        has_ancestor = any(word == "Atlas" for word, _, _ in heading)
        return True if has_ancestor and "Cedar" not in rows else None

    c.wait("sticky-atlas-with-cedar-offscreen", sticky)
    c.page("Cedar")
    c.seat.click(SIDEBAR // 2, TAB_LIST_TOP + TAB_HEIGHT // 2)
    c.page("Atlas")


CASES = [
    (ctrl_t, ""),
    (middle_link, ""),
    (default_button_appends, ""),
    (button_placement, settings(move_new_tab_button="start")),
    (folded_warning, ""),
    (auto_fold_and_expand, settings(auto_fold=True, auto_expand=True)),
    (background_expands_parent, settings(auto_expand_on_new=True)),
    (group_on_close, settings(auto_group_on_close=True)),
    # Releasing a long drag over the page tears the tab off in "win" mode.
    (drag_hover, settings(dnd_outside="data")),
    (drag_modifier, settings(dnd_expand_modifier="shift", dnd_expand_delay=1600)),
    (panel_drop_start, settings(dnd_tab_to_panel_position="start", activate_last_on_panel_switch=False)),
    # A cancelled drag ends over the page, which tears off after the delay in "win" mode.
    (hover_switches_panel, settings(dnd_outside="data")),
    (hidden_panel_drop, ""),
    (sticky_ancestor, settings(sticky_ancestors=True, sticky_ancestors_limit="1")),
]

if __name__ == "__main__":
    main(CASES)
