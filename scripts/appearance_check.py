"""Check sidebar appearance in a private cage + nested niri seat.

Run from scripts/: python appearance_check.py OUT [--case CASE]
Build browser and vpointer into CARGO_TARGET_DIR first.
"""

import argparse
import json
import re
import time
from pathlib import Path

import seat
from layout import (APPEARANCE_FIXTURE_LINK, BOOKMARKS_BUTTON, FIRST_PINNED_TILE, MARGIN, NOTICE_REGION,
                    PAGE_MIDDLE, PAGE_X, PAGE_Y, PANEL_REDDIT, PANEL_TABS, PREVIEW_PROBE_X, SCREEN_HEIGHT,
                    SIDEBAR_WIDTH, STYLE, TAB_HEIGHT, TAB_LIST_TOP, TAB_PITCH, TOP_HISTORY_BUTTON,
                    TOP_HISTORY_NAV_LAYOUT, seat_px, sidebar_button, tab_row, tooltip_caption_region,
                    unread_marker_region)
from sidebar_check import pixels, require, words
from tab_menu_check import Probe as MenuProbe, text_positions

CTRL = ("ctrl",)
ATLAS = (35, 125, 85)
BIRCH = (38, 52, 87)
FRAME_TEXT = (204, 204, 204)
BADGE_MAGENTA = (255, 0, 255)
URGENT_RED = (217, 83, 79)
TAB_REGION = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 6 * TAB_PITCH)
SIDEBAR_ROWS = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, SCREEN_HEIGHT - TAB_LIST_TOP)
SNAPSHOT_LOG = re.compile(r"webkit snapshot: tab=\d+, request=\d+, size=Some\(\(\d+, \d+\)\)")


class Probe(MenuProbe):
    def url(self, title):
        return f"http://127.0.0.1:{self.server.server_port}/appearance.html?name={title}"

    def open(self, title, *, new=False):
        if new:
            self.seat.key("t", CTRL)
        self.navigate_url(self.url(title))
        self.page(f"{title} document")
        self.locate(title)

    def page(self, heading):
        area = (PAGE_X, PAGE_Y, seat_px(560), seat_px(105))
        self.wait(f"page-{heading.lower().replace(' ', '-')}",
                  lambda image: next(iter(text_positions(image, heading, area, psm=7)), None))

    def locate(self, title, *, unread_color=None):
        def found(image):
            for index in range(6):
                marker = unread_marker_region(index, level=0)
                if unread_color is not None and unread_color not in pixels(image, marker):
                    continue
                y = tab_row(index)[1]
                area = (seat_px(29), y - TAB_HEIGHT // 2, SIDEBAR_WIDTH // 2, TAB_HEIGHT)
                if text_positions(image, title, area, psm=7):
                    return (SIDEBAR_WIDTH // 2, y)
            return None
        return tuple(self.wait(f"tab-{title.lower()}", found))

    def row_color(self, index, color, *, expected=True, level=0):
        area = unread_marker_region(index, level=level)
        label = f"unread-{index}-{expected}"
        return self.wait(label, lambda image: True if (color in pixels(image, area)) == expected else None)

    def page_color(self, expected):
        x, y = PAGE_MIDDLE
        return self.wait(f"page-rgb-{expected[0]}", lambda image: (x, y) if pixels(image, (x, y, 1, 1)) == [expected] else None)

    def notice(self, label, count=1):
        def found(image):
            entries = text_positions(image, label, NOTICE_REGION)
            return entries if len(entries) == count else None
        return self.wait(f"notice-{label.lower().replace(' ', '-')}-{count}", found)

    def add_child(self, title, rows):
        self.seat.click(*tab_row(rows), button="middle")
        self.open(title)


def preview_pixels(image, x, y):
    strip = pixels(image, (x, y, 1, seat_px(170)))
    return strip.index(ATLAS) if ATLAS in strip else None


def preview_case(probe, *, inline=False):
    probe.open("Atlas")
    probe.open("Birch", new=True)
    _, y = probe.locate("Atlas")
    x = SIDEBAR_WIDTH - seat_px(20) if inline else PREVIEW_PROBE_X
    anchor = (TAB_LIST_TOP + 2 * TAB_PITCH) if inline else y
    probe.seat.move(SIDEBAR_WIDTH // 2, y)
    early = probe.seat.screenshot("before-delay")
    require(preview_pixels(early, x, anchor) is None, "preview appeared before the hover delay")
    start = probe.wait("snapshot-from-inactive-tab", lambda image: preview_pixels(image, x, anchor))
    probe.page_color(BIRCH)
    require(SNAPSHOT_LOG.search(probe.engine_log()), "no pixel-bearing WebKit snapshot in the engine log")
    if not inline:
        step = seat_px(8)
        probe.seat.move(SIDEBAR_WIDTH // 2, y + step)
        probe.wait("snapshot-follows-pointer", lambda image: True if preview_pixels(image, x, anchor) == start + step else None)
    probe.seat.move(*PAGE_MIDDLE)
    probe.wait("preview-dismissed", lambda image: True if preview_pixels(image, x, anchor) is None else None)
    probe.page_color(BIRCH)


def preview_without_image_case(probe):
    _, y = probe.locate("New Tab")
    area = (seat_px(5), y + TAB_HEIGHT // 2 + seat_px(2), SIDEBAR_WIDTH - seat_px(10), seat_px(44))
    probe.seat.move(SIDEBAR_WIDTH // 2, y)
    probe.wait("inline-fallback-title-without-snapshot", lambda image: next(iter(text_positions(image, "New Tab", area)), None))
    require(not SNAPSHOT_LOG.search(probe.engine_log()), "blank tab unexpectedly produced a snapshot")
    probe.seat.move(*PAGE_MIDDLE)
    probe.wait("caption-dismissed", lambda image: True if not text_positions(image, "New Tab", area) else None)


def disabled_preview_fallback_case(probe):
    _, y = probe.locate("New Tab")
    tooltip = tooltip_caption_region(y)
    inline = (seat_px(5), y + TAB_HEIGHT // 2 + seat_px(2), SIDEBAR_WIDTH - seat_px(10), seat_px(44))
    probe.seat.move(SIDEBAR_WIDTH // 2, y)
    probe.wait("disabled-inline-fallback-uses-tooltip", lambda image: next(iter(text_positions(image, "New Tab", tooltip, psm=7)), None))
    image = probe.seat.screenshot("no-inline-fallback")
    require(not text_positions(image, "New Tab", inline), "inline caption appeared with fallback off")


def typography_case(probe):
    probe.navigate_url(probe.url("Birch"))
    probe.page("Birch document")
    probe.seat.key("t", CTRL)
    probe.navigate_url(probe.url("Paper+Trail+Horizon+Glacier"))
    area = (seat_px(27), TAB_LIST_TOP, SIDEBAR_WIDTH - seat_px(60), TAB_HEIGHT + seat_px(40))

    def several_lines(image):
        paper = text_positions(image, "Paper", area)
        glacier = text_positions(image, "Glacier", area)
        if paper and glacier and glacier[0][1] > paper[0][1] + seat_px(10):
            return paper[0], glacier[0]
        return None

    probe.wait("wraps-words-into-more-than-one-title-line", several_lines)
    short = (seat_px(27), TAB_LIST_TOP, SIDEBAR_WIDTH - seat_px(60), 4 * TAB_PITCH)
    probe.seat.key("t", CTRL)
    probe.navigate_url(probe.url("Cedar"))
    probe.page("Cedar document")

    def compact_short_row(image):
        cedar = text_positions(image, "Cedar", short)
        paper = text_positions(image, "Paper", short)
        return cedar and paper and abs(paper[0][1] - cedar[0][1] - TAB_PITCH) <= 3 or None

    probe.wait("short-title-uses-one-row", compact_short_row)
    probe.seat.key("w", CTRL)
    probe.wait("long-title-visible-again", several_lines)
    target, icon_area = close_button_probe()
    image = probe.seat.screenshot("persistent-close-without-hover")
    require(close_icon_visible(image, icon_area), "close icon was not visible without hovering")
    probe.seat.click(*target)
    probe.wait("always-visible-close-removes-tab", lambda image: True if not text_positions(image, "Paper", area) else None)


def close_button_probe():
    x = SIDEBAR_WIDTH - MARGIN - TAB_HEIGHT // 2
    y = tab_row(0)[1]
    edge = seat_px(5)
    return (x, y), (x - edge, y - edge, edge * 2, edge * 2)


def close_icon_visible(image, area):
    return any(min(color) >= 120 for color in pixels(image, area))


def hidden_close_case(probe):
    probe.open("Atlas")
    target, area = close_button_probe()
    probe.seat.move(*target)
    image = probe.seat.screenshot("close-hidden-on-hover")
    require(not close_icon_visible(image, area), "close icon appeared with None selected")
    probe.seat.click(*target)
    probe.page_color(ATLAS)
    probe.locate("Atlas")


def start_media(probe, *, in_frame=False):
    name = "appearance-media-frame" if in_frame else "appearance-media"
    url = f"http://127.0.0.1:{probe.server.server_port}/{name}.html"
    probe.navigate_url(url)
    media_status(probe, "ready")
    start = probe.wait("start-media", lambda image: next(iter(text_positions(image, "Start tone", (PAGE_X, PAGE_Y, 450, 180))), None))
    offset = len(probe.engine_log())
    probe.seat.click(*start)
    media_status(probe, "playing")
    probe.audio(offset, (True, False))


def media_case(probe):
    start_media(probe)
    audio_x = MARGIN + STYLE["TAB_PADDING"] + STYLE["FAVICON"] + STYLE["FAV_MARGIN"] + STYLE["AUDIO_BUTTON"] // 2
    badge = (audio_x, tab_row(0)[1])
    for muted in (True, False):
        offset = len(probe.engine_log())
        probe.seat.click(*badge)
        probe.audio(offset, (True, muted))
    probe.seat.click(*badge, button="middle")
    media_status(probe, "paused", "middle-first")
    probe.seat.click(*badge)
    media_status(probe, "playing", "left-resume")
    probe.seat.click(*badge, button="middle")
    media_status(probe, "paused", "middle-second")
    probe.seat.click(*badge, button="middle")
    media_status(probe, "playing", "middle-resume")
    offset = (STYLE["NAV_BUTTON"] - STYLE["AUDIO_ICON_SIZE"]) // 2
    panel_badge = (PANEL_TABS[0] - offset, PANEL_TABS[1] + offset)
    probe.seat.click(*panel_badge, button="middle")
    media_status(probe, "paused", "panel-pause")
    probe.seat.click(*badge)
    media_status(probe, "playing", "row-resumes-panel-pause")


def framed_media_case(probe):
    start_media(probe, in_frame=True)
    x = MARGIN + STYLE["TAB_PADDING"] + STYLE["FAVICON"] + STYLE["FAV_MARGIN"] + STYLE["AUDIO_BUTTON"] // 2
    badge = (x, tab_row(0)[1])
    probe.seat.click(*badge, button="middle")
    media_status(probe, "paused", "same-origin-frame-paused")
    probe.seat.click(*badge)
    media_status(probe, "playing", "same-origin-frame-resumed")


def pinned_media_case(probe):
    start_media(probe)
    probe.context(probe.locate("Media"), first="Pin")
    probe.choose("Pin")
    badge = (FIRST_PINNED_TILE[0] + seat_px(8), FIRST_PINNED_TILE[1] - seat_px(7))
    offset = len(probe.engine_log())
    probe.seat.click(*badge)
    probe.audio(offset, (True, True))
    probe.seat.click(*badge, button="middle")
    media_status(probe, "paused", "pinned-badge-pause")
    probe.seat.click(*badge)
    media_status(probe, "playing", "pinned-badge-resume")


def media_status(probe, state, step="initial"):
    probe.seat.move(*PAGE_MIDDLE)
    area = (PAGE_X + seat_px(12), PAGE_Y + seat_px(32), seat_px(560), seat_px(82))

    def observe(image):
        seen = " ".join(word.lower() for word, _, _ in words(image, area, psm=7))
        return seen if seen == f"media {state}" else None

    probe.wait(f"media-{state}-{step}", observe)


def adornment_case(probe):
    probe.open("Atlas")
    probe.seat.click(*APPEARANCE_FIXTURE_LINK, button="middle")
    _, cedar_y = probe.locate("Cedar")
    probe.page_color(ATLAS)
    index = round((cedar_y - tab_row(0)[1]) / TAB_PITCH)
    probe.row_color(index, FRAME_TEXT, level=1)
    tint_probe = (SIDEBAR_WIDTH // 2, cedar_y, 1, 1)
    probe.wait("domain-tints-unselected-row", lambda image: True
               if pixels(image, tint_probe) != [(40, 40, 40)] else None)
    badge_region = (SIDEBAR_WIDTH - seat_px(38), cedar_y - TAB_HEIGHT // 2, seat_px(33), TAB_HEIGHT)
    probe.wait("rule-colors-cedar-badge", lambda image: True if BADGE_MAGENTA in pixels(image, badge_region) else None)
    probe.seat.click(SIDEBAR_WIDTH // 2, cedar_y)
    probe.page("Cedar document")
    probe.seat.move(*PAGE_MIDDLE)
    probe.row_color(index, FRAME_TEXT, expected=False, level=1)


def panel_urgent_marker(image, button):
    x, y = button
    size = STYLE["NAV_BUTTON"]
    area = (x - size // 2, y - size // 2, size, size)
    return URGENT_RED in pixels(image, area)


def panel_urgent_pin_case(probe, position):
    def check(label, *, tab_badge, panel_mark):
        def observe(image):
            colors = pixels(image, SIDEBAR_ROWS)
            badge_visible = BADGE_MAGENTA in colors
            marks = [panel_urgent_marker(image, button) for button in (PANEL_TABS, PANEL_REDDIT)]
            if badge_visible != tab_badge or marks != [panel_mark, False]:
                return None
            point = None
            if badge_visible:
                offset = colors.index(BADGE_MAGENTA)
                point = (offset % SIDEBAR_WIDTH, TAB_LIST_TOP + offset // SIDEBAR_WIDTH)
            return {"tab_badge": badge_visible, "badge_point": point,
                    "tabs_panel_mark": marks[0], "reddit_panel_mark": marks[1]}
        return probe.wait(label, observe)

    probe.navigate_url(probe.url("Atlas"))
    probe.page("Atlas document")
    probe.seat.click(*APPEARANCE_FIXTURE_LINK, button="middle")
    cedar = probe.wait("tab-cedar", lambda image: next(iter(text_positions(image, "Cedar", SIDEBAR_ROWS)), None))
    check("urgent-tab-active-panel-no-mark", tab_badge=True, panel_mark=False)
    probe.seat.click(*PANEL_REDDIT)
    probe.navigate_url(probe.url("Birch"))
    probe.page("Birch document")
    check("regular-tab-marks-inactive-owning-panel", tab_badge=False, panel_mark=True)

    probe.seat.click(*PANEL_TABS)
    probe.page("Atlas document")
    probe.context(cedar, first="Pin")
    probe.choose("Pin")
    check("urgent-pin-active-panel-no-mark", tab_badge=True, panel_mark=False)
    probe.seat.click(*PANEL_REDDIT)
    probe.page("Birch document")
    local = position == "panel"
    check("urgent-pin-inactive-panel-scope", tab_badge=not local, panel_mark=local)

    probe.seat.click(*PANEL_TABS)
    probe.page("Atlas document")
    selected = check("urgent-pin-panel-selected-no-mark", tab_badge=True, panel_mark=False)
    badge_x, badge_y = selected["badge_point"]
    # The pin's badge is at the lower right of its tile, including in a side column.
    probe.seat.click(badge_x - seat_px(6), badge_y - seat_px(6))
    probe.page("Cedar document")
    check("activated-pin-clears-urgency", tab_badge=False, panel_mark=False)
    probe.seat.click(*PANEL_REDDIT)
    probe.page("Birch document")
    check("cleared-pin-does-not-mark-inactive-panel", tab_badge=False, panel_mark=False)


def bookmark_unread_case(probe):
    probe.open("Atlas")
    probe.seat.click(*BOOKMARKS_BUTTON)
    area = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, seat_px(160))
    bookmark = probe.wait("bookmark-opens-in-background", lambda image: next(iter(text_positions(image, "Cedar bookmark", area)), None))
    probe.seat.click(*bookmark, button="middle")
    probe.seat.click(*PANEL_TABS)
    probe.locate("Atlas")
    cedar = probe.locate("Cedar")
    probe.page_color(ATLAS)
    index = round((cedar[1] - tab_row(0)[1]) / TAB_PITCH)
    probe.row_color(index, FRAME_TEXT)
    probe.seat.click(*cedar)
    probe.page("Cedar document")
    probe.seat.move(*PAGE_MIDDLE)
    probe.row_color(index, FRAME_TEXT, expected=False)


def history_unread_case(probe):
    probe.open("Cedar")
    probe.open("Atlas")
    probe.seat.click(*TOP_HISTORY_BUTTON)
    area = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, seat_px(180))
    visit = probe.wait("cedar-history-visit", lambda image: next(iter(text_positions(image, "Cedar", area)), None))
    probe.seat.click(*visit, button="middle")
    probe.seat.click(*sidebar_button(1))
    # The same title is still visible in History until the tab view repaints.
    cedar = probe.locate("Cedar", unread_color=FRAME_TEXT)
    probe.page_color(ATLAS)
    index = round((cedar[1] - tab_row(0)[1]) / TAB_PITCH)
    probe.row_color(index, FRAME_TEXT)
    probe.seat.click(*cedar)
    probe.page("Cedar document")
    probe.seat.move(*PAGE_MIDDLE)
    probe.row_color(index, FRAME_TEXT, expected=False)


def seed_bookmark(out, server):
    path = out / "data/browser/bookmarks.json"
    path.parent.mkdir(parents=True)
    nodes = [dict(id=index + 1, kind="folder", title=title, parent=None, url=None,
                  index=index, added=0)
             for index, title in enumerate(("Bookmarks Toolbar", "Bookmarks Menu", "Other Bookmarks"))]
    url = f"http://127.0.0.1:{server.server_port}/appearance.html?name=Cedar"
    nodes.append(dict(id=4, kind="bookmark", title="Cedar bookmark", parent=3, url=url, index=0, added=1))
    path.write_text(json.dumps({"next_id": 5, "nodes": nodes}))


def tooltip_case(probe):
    probe.open("Atlas")
    _, y = probe.locate("Atlas")
    area = tooltip_caption_region(y)
    probe.seat.move(SIDEBAR_WIDTH // 2, y)
    early = probe.seat.screenshot("tooltip-before-delay")
    require(not text_positions(early, "Atlas", area, psm=7), "tooltip appeared before the delay")
    probe.wait("tooltip-after-delay", lambda image: next(iter(text_positions(image, "Atlas", area, psm=7)), None))
    probe.seat.move(*PAGE_MIDDLE)
    probe.wait("tooltip-dismissed", lambda image: True if not text_positions(image, "Atlas", area, psm=7) else None)


def chrome_case(probe):
    x = SIDEBAR_WIDTH - seat_px(10)
    probe.open("Atlas")
    probe.seat.key("t", CTRL)
    def profile(image):
        rows = pixels(image, (x, TAB_LIST_TOP + seat_px(5), 1, 2 * TAB_HEIGHT - seat_px(8)))
        # The active tab is the light plate tinted with the built-in blue accent.
        first = sum(red > 180 and blue - red > 30 for red, _, blue in rows)
        if (250, 250, 250) in rows and first in range(TAB_HEIGHT - seat_px(9), TAB_HEIGHT - seat_px(4)):
            return first
        return None
    probe.wait("light-plain-compact", profile)
    # Nested niri's winit output is 1280×720, independent of the outer seat's mode.
    overflow_rows = (SCREEN_HEIGHT - TAB_LIST_TOP) // (TAB_PITCH - seat_px(3)) + 4
    for _ in range(overflow_rows):
        probe.seat.key("t", CTRL)
    height = SCREEN_HEIGHT
    thumb_y = TAB_LIST_TOP + seat_px(34)
    area = (0, thumb_y, seat_px(16), 1)
    def thumb_width(image):
        return sum(155 <= red <= 201 for red, _, _ in pixels(image, area))
    probe.wait("left-scrollbar-on-overflow", lambda image: thumb_width(image)
               if thumb_width(image) >= seat_px(11) else None)
    probe.seat.drag((seat_px(5), thumb_y), (seat_px(5), height - seat_px(30)))
    probe.seat.move(SIDEBAR_WIDTH // 2, thumb_y)
    probe.wait("scrollbar-thumb-drags", lambda image: True if thumb_width(image) == 0 else None)
    viewport = (seat_px(29), TAB_LIST_TOP, SIDEBAR_WIDTH // 2, height - TAB_LIST_TOP)
    probe.wait("scrollbar-reveals-bottom-tab", lambda image: next(iter(text_positions(image, "Atlas", viewport, psm=6)), None))


def toolbar_copy_case(probe):
    probe.open("Atlas")
    probe.add_child("Birch", 1)
    atlas = probe.locate("Atlas")
    # The first Ctrl-click includes the active child by default.
    probe.modified_click_at(atlas, "ctrl")
    probe.context(atlas, first="Copy URLs")
    probe.choose("Copy URLs")
    probe.paste(f"- {probe.url('Atlas')}\n  - {probe.url('Birch')}")
    probe.context(atlas, first="Copy titles")
    probe.choose("Copy titles")
    probe.paste("- Atlas\n  - Birch")


def fold(probe, title):
    _, y = probe.locate(title)
    favicon_x = MARGIN + STYLE["TAB_PADDING"] + STYLE["FAV_MARGIN"] + STYLE["FAVICON"] // 2
    probe.seat.click(favicon_x, y)
    return SIDEBAR_WIDTH // 2, y


def close_and_restore_case(probe):
    probe.open("Atlas")
    probe.open("Birch", new=True)
    probe.add_child("Cedar", 2)
    probe.open("Delta", new=True)
    probe.add_child("Ember", 4)
    fold(probe, "Birch")
    delta = fold(probe, "Delta")
    close_folded_branch(probe, delta)
    first_row = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_PITCH)
    probe.wait("second-parent-ready", lambda image: next(iter(text_positions(image, "Birch", first_row)), None))
    close_folded_branch(probe, tab_row(0))
    stacked = probe.notice("Undo", count=2)
    older = min(stacked, key=lambda point: point[1])
    probe.seat.move(*older)
    time.sleep(6)
    hovered = probe.seat.screenshot("notices-stay-visible-while-hovered")
    require(len(text_positions(hovered, "Undo", NOTICE_REGION)) == 2, "a hovered notice expired")
    probe.seat.click(*older)
    fold(probe, "Delta")
    probe.locate("Ember")
    dismiss, = probe.notice("Dismiss")
    probe.seat.click(*dismiss)
    probe.wait("dismissed-without-reopening", lambda image: True if not text_positions(image, "Undo", NOTICE_REGION) else None)
    image = probe.seat.screenshot("restored-group-rows")
    rows = {word for word, _, _ in words(image, TAB_REGION)}
    require(not ({"Birch", "Cedar"} & rows), "undo of an older group restored another close")
    probe.seat.key("t", ("ctrl", "shift"))
    fold(probe, "Birch")
    cedar = probe.locate("Cedar")
    probe.seat.click(*cedar, button="middle")
    probe.wait("cedar-closed", lambda image: True if not text_positions(image, "Cedar", TAB_REGION) else None)
    probe.context(probe.locate("Birch"))
    probe.tool(0)
    probe.locate("Cedar")
    probe.seat.key("t", ("ctrl", "shift"))
    time.sleep(.4)
    image = probe.seat.screenshot("menu-undo-consumed-cedar")
    require(len(text_positions(image, "Cedar", TAB_REGION)) == 1, "shortcut reopened a consumed row")


def close_folded_branch(probe, point):
    probe.seat.click(*point, button="middle")
    warning = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, 2 * TAB_PITCH)
    confirm = probe.wait("confirm-folded-close", lambda image: next(iter(text_positions(image, "Close tabs", warning)), None))
    probe.seat.click(*confirm)


CASES = {
    "popup": (preview_case, {"tabs.preview": True, "tabs.preview_delay": 1200}),
    "inline": (lambda probe: preview_case(probe, inline=True), {
        "tabs.preview": True, "tabs.preview_delay": 1200, "tabs.preview_mode": "i",
        "tabs.preview_inline_height": 110,
    }),
    "preview-without-image": (preview_without_image_case, {"tabs.preview": True}),
    "preview-fallback-disabled": (disabled_preview_fallback_case, {"tabs.preview": True, "tabs.preview_popup_fallback": "n"}),
    "close-hidden": (hidden_close_case, {"tabs.close_button": "none"}),
    "typography": (typography_case, {"sidebar.font_size": "xxl", "tabs.title_lines_max": 3,
                                      "tabs.close_button": "always"}),
    "media": (media_case, {}),
    "framed-media": (framed_media_case, {}),
    "pinned-media": (pinned_media_case, {}),
    "bookmark-unread": (bookmark_unread_case, {"tabs.unread_mark": True}),
    "history-unread": (history_unread_case, {"tabs.unread_mark": True,
                                            "sidebar.nav_layout": TOP_HISTORY_NAV_LAYOUT}),
    "adornments": (adornment_case, {
        "tabs.unread_mark": True, "tabs.colorize": True,
        "tabs.badge_rules": "title:^Cedar$; value:42; urgent; bg:magenta",
    }),
    **{
        f"panel-urgent-pin-{position}": (lambda probe, pos=position: panel_urgent_pin_case(probe, pos), {
            "tabs.pinned_position": position, "sidebar.hide_empty_panels": False,
            "sidebar.nav_layout": "panels", "tabs.badge_rules": "title:^Cedar$; minIdleTime:1; urgent; bg:#ff00ff",
        })
        for position in ("panel", "top", "left", "right")
    },
    "tooltip": (tooltip_case, {"sidebar.tooltip_delay": 1200, "tabs.url_in_tooltip": "none"}),
    "chrome": (chrome_case, {"sidebar.color_scheme": "light", "sidebar.theme": "plain",
                             "sidebar.density": "compact", "sidebar.show_scrollbar": True,
                             "sidebar.native_scrollbars_left": True,
                             "sidebar.native_scrollbars_thin": False}),
    "copy": (toolbar_copy_case, {
        "sidebar.copy_tree_indent": "  ", "sidebar.copy_multi_bullet": "- ",
        "menu.tab_layout": '["copy_urls","copy_titles"]',
    }),
    "notices": (close_and_restore_case, {}),
}


def run_case(out, binary, server, case):
    check, prefs = CASES[case]
    # The pixel probes use reverse creation order as fixture geometry.
    prefs = {"tabs.move_new_tab": "start", **prefs}
    config = out / "config/browser"
    config.mkdir(parents=True, exist_ok=True)
    entries = [f"{json.dumps(key)} = {json.dumps(value)}" for key, value in prefs.items()]
    (config / "prefs.toml").write_text("\n".join(entries) + "\n")
    if case == "bookmark-unread":
        seed_bookmark(out, server)
    with seat.Seat([str(binary)], out, height=SCREEN_HEIGHT, scale=1,
                   env={"RUST_LOG": "browser=debug", "HOME": str(out / "home")}) as private:
        probe = Probe(private, server)
        try:
            startup_region = SIDEBAR_ROWS if case.startswith("panel-urgent-pin-") else TAB_REGION
            probe.wait("startup", lambda image: next(iter(text_positions(image, "New Tab", startup_region)), None), timeout=20)
            check(probe)
        finally:
            (out / "observations.json").write_text(json.dumps(probe.observations, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--case", action="append", choices=CASES)
    parser.add_argument("--binary", type=Path, default=seat.TARGET / "debug/browser")
    args = parser.parse_args()
    binary = args.binary.resolve()
    require(binary.is_file() and seat.VPOINTER.is_file(), f"missing {binary} or {seat.VPOINTER}")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    results = {}
    with seat.serve_fixtures() as server:
        for case in args.case or CASES:
            try:
                run_case(out / case, binary, server, case)
                results[case] = "PASS"
            except (AssertionError, RuntimeError) as error:
                results[case] = f"FAIL: {error}"
            print(f"{case}: {results[case]}", flush=True)
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    return not all(result == "PASS" for result in results.values())


if __name__ == "__main__":
    raise SystemExit(main())
