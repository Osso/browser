"""Browser geometry in the default scale-1 output of the 1280×720 private seat.

BROWSER_SEAT_TEXT_SCALE sets the GNOME text factor, not the output scale.
Values not exposed as Rust style tokens mirror the local control offsets.
"""

import os
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def style_constants():
    source = (ROOT / "src/browser/style.rs").read_text()
    values = {}
    for name, expression in re.findall(r"pub const (\w+): f32 = ([^;]+);", source):
        # Rust style expressions use previously declared constants and arithmetic.
        expression = re.sub(r"\b[A-Z][A-Z_0-9]*\b", lambda m: str(values[m[0]]), expression)
        if not re.fullmatch(r"[\d.\s()+*/-]+", expression):
            raise ValueError(f"Unsupported style expression for {name}: {expression}")
        values[name] = eval(expression, {"__builtins__": {}})
    return values


TEXT_SCALE = float(os.environ.get("BROWSER_SEAT_TEXT_SCALE", "1.0"))


def seat_px(base):
    return round(base * TEXT_SCALE)


# Keep the precision of the Rust arithmetic until all expressions are evaluated.
BASE_STYLE = style_constants()
STYLE = {name: seat_px(value) for name, value in BASE_STYLE.items()}
SIDEBAR_WIDTH = STYLE["SIDEBAR_WIDTH"]
TOOLBAR_HEIGHT = STYLE["TOOLBAR_HEIGHT"]
ADDRESS_HEIGHT = STYLE["ADDRESS_HEIGHT"]
TAB_HEIGHT = STYLE["TAB_HEIGHT"]
MARGIN = STYLE["MARGIN"]
SIDEBAR_TOP = STYLE["SIDEBAR_TOP"]
NAV_BUTTON = STYLE["NAV_BUTTON"]
NAV_HEIGHT = STYLE["NAV_HEIGHT"]
GRID_GAP = STYLE["GRID_GAP"]
GRID_INSET = STYLE["GRID_INSET"]
PINNED_SIZE = STYLE["PINNED_SIZE"]
SUGGESTION_HEIGHT = STYLE["SUGGESTION_HEIGHT"]
SCREEN_WIDTH, SCREEN_HEIGHT = 1280, 720
WINDOW_PICKER_WIDTH = STYLE["WINDOW_PICKER_WIDTH"]
WINDOW_PREVIEW_HEIGHT = STYLE["WINDOW_PREVIEW_HEIGHT"]
WINDOW_PICKER_REGION = ((SCREEN_WIDTH - WINDOW_PICKER_WIDTH) // 2, SCREEN_HEIGHT // 4,
                        WINDOW_PICKER_WIDTH, SCREEN_HEIGHT // 2)
PAGE_BORDER = STYLE["PAGE_BORDER"]
PAGE_INSET = STYLE["PAGE_GAP"] + PAGE_BORDER
PAGE_X, PAGE_Y = SIDEBAR_WIDTH + PAGE_INSET, TOOLBAR_HEIGHT + PAGE_INSET
PAGE_ORIGIN = (PAGE_X, PAGE_Y)


def page_point(x, y):
    return PAGE_X + seat_px(x), PAGE_Y + seat_px(y)


def page_crop(left, top, right, bottom):
    return (*page_point(left, top), *page_point(right, bottom))


TOOLBAR_PADDING = STYLE["TOOLBAR_PADDING"]
TOOLBAR_NAV_SLOT = STYLE["TOOLBAR_NAV_SLOT"]
TOOLBAR_CENTER_Y = TOOLBAR_HEIGHT // 2


def toolbar_button(index):
    x = SIDEBAR_WIDTH + TOOLBAR_PADDING + index * TOOLBAR_NAV_SLOT
    return x + TOOLBAR_NAV_SLOT // 2, TOOLBAR_CENTER_Y


BACK, FORWARD, RELOAD = (toolbar_button(index) for index in range(3))
ADDRESS_LEFT = SIDEBAR_WIDTH + TOOLBAR_PADDING + 3 * TOOLBAR_NAV_SLOT + STYLE["TOOLBAR_ADDRESS_GAP"]
ADDRESS_RIGHT = SCREEN_WIDTH - TOOLBAR_PADDING
ADDRESS_TOP = (TOOLBAR_HEIGHT - ADDRESS_HEIGHT) // 2
ADDRESS_BOTTOM = ADDRESS_TOP + ADDRESS_HEIGHT
# Include one pixel before the text.
ADDRESS_TEXT_LEFT = (ADDRESS_LEFT + STYLE["ADDRESS_PADDING"]
                     + STYLE["ADDRESS_ICON"] + STYLE["ADDRESS_ICON_GAP"] - 1)
ADDRESS_CLICK = ((ADDRESS_LEFT + ADDRESS_RIGHT) // 2, TOOLBAR_CENTER_Y)
STAR_SIZE = ADDRESS_HEIGHT - seat_px(2)
STAR_X = ADDRESS_RIGHT - STYLE["ADDRESS_PADDING"] - STAR_SIZE // 2
BOOKMARK_STAR = (STAR_X, TOOLBAR_CENTER_Y)
BOOKMARK_STAR_REGION = (STAR_X - STAR_SIZE // 2, ADDRESS_TOP,
                        STAR_X + STAR_SIZE // 2, ADDRESS_BOTTOM)
# OCR only the text-bearing interior, excluding the action buttons and capsule.
ADDRESS_REGION = (ADDRESS_TEXT_LEFT, ADDRESS_TOP + 2,
                  BOOKMARK_STAR_REGION[0] - STAR_SIZE, ADDRESS_BOTTOM - 2)
# Match the clamped popup at the mouse position (bookmark_menu.rs).
BOOKMARK_MENU_WIDTH = seat_px(218)
BOOKMARK_EDITOR_WIDTH = seat_px(320)
BOOKMARK_POPUP_MAX_HEIGHT = seat_px(302)
BOOKMARK_MENU_ROW_HEIGHT = seat_px(29)


def bookmark_menu_item(bounds, index):
    left, top, right, _ = bounds
    return (left + right) // 2, top + index * BOOKMARK_MENU_ROW_HEIGHT + BOOKMARK_MENU_ROW_HEIGHT // 2


def bookmark_popup(anchor, *, editor=False):
    width = BOOKMARK_EDITOR_WIDTH if editor else BOOKMARK_MENU_WIDTH
    x = min(anchor[0], SCREEN_WIDTH - width)
    y = min(anchor[1], SCREEN_HEIGHT - BOOKMARK_POPUP_MAX_HEIGHT)
    height = seat_px(225 if editor else 205)
    inset = seat_px(5)
    return x + inset, y + inset, x + width - inset, y + height


SUGGESTION_TOP = ADDRESS_BOTTOM + STYLE["SUGGESTION_OFFSET"]
SUGGESTION_ROWS_TOP = SUGGESTION_TOP + 1 + STYLE["SUGGESTION_PADDING"]


SUGGESTION_TEXT_LEFT = (ADDRESS_LEFT + 2 + STYLE["SUGGESTION_PADDING"]
                        + STYLE["SUGGESTION_ROW_PADDING"] + STYLE["SUGGESTION_ICON"]
                        + STYLE["SUGGESTION_ICON_GAP"] - 2)


def suggestion_crop(index, width=385):
    top = SUGGESTION_ROWS_TOP + index * SUGGESTION_HEIGHT
    return (SUGGESTION_TEXT_LEFT, top + 2,
            min(SUGGESTION_TEXT_LEFT + seat_px(width), ADDRESS_RIGHT),
            top + SUGGESTION_HEIGHT - 2)


SEARCH_ROW = suggestion_crop(0)
# A visited page has its title above its address.
HISTORY_ROW = (*suggestion_crop(1)[:3],
               SUGGESTION_ROWS_TOP + SUGGESTION_HEIGHT + STYLE["SUGGESTION_PAGE_HEIGHT"] - 2)


def suggestion_list(pages):
    """The first row and `pages` visited pages, without the web page below."""
    return (ADDRESS_TEXT_LEFT, SUGGESTION_TOP, ADDRESS_RIGHT,
            SUGGESTION_ROWS_TOP + SUGGESTION_HEIGHT + pages * STYLE["SUGGESTION_PAGE_HEIGHT"])


SUGGESTIONS = suggestion_list(4)

# The default horizontal panel bar is as tall as the address toolbar.
TAB_LIST_TOP = TOOLBAR_HEIGHT + MARGIN
TAB_PITCH = TAB_HEIGHT + MARGIN


def tab_row(index):
    return SIDEBAR_WIDTH * 5 // 13, TAB_LIST_TOP + index * TAB_PITCH + TAB_HEIGHT // 2


def sidebar_button(index):
    x = GRID_INSET + NAV_BUTTON // 2 + index * (NAV_BUTTON + GRID_GAP)
    return x, SIDEBAR_TOP + NAV_HEIGHT // 2


def panel_nav_width(slots):
    available = SIDEBAR_WIDTH - GRID_INSET - MARGIN - (slots - 1) * GRID_GAP
    return min(NAV_BUTTON, available // slots)


def panel_nav_slot(index, slots):
    width = panel_nav_width(slots)
    return GRID_INSET + index * (width + GRID_GAP) + width // 2, SIDEBAR_TOP + NAV_HEIGHT // 2


def panel_nav_count_box(index, slots):
    center, _ = panel_nav_slot(index, slots)
    width = panel_nav_width(slots)
    right = center + (width + 1) // 2
    count_width = STYLE["NAV_COUNT_FONT"] - MARGIN
    return right - count_width, SIDEBAR_TOP + MARGIN, count_width, STYLE["NAV_COUNT_LINE"]


FIRST_TAB_ROW = tab_row(0)
SECOND_TAB_ROW = tab_row(1)
APPEARANCE_FIXTURE_LINK = page_point(92, 140)
PREVIEW_PROBE_X = SIDEBAR_WIDTH + STYLE["PREVIEW_EDGE"] + seat_px(210)
NOTICE_REGION = (0, SCREEN_HEIGHT - seat_px(175), SIDEBAR_WIDTH, seat_px(175))


def unread_marker_region(index, *, level=0):
    top = TAB_LIST_TOP + index * TAB_PITCH
    size = STYLE["UNREAD_SIZE"] + seat_px(1)
    left = MARGIN + STYLE["UNREAD_OFFSET_X"] + level * STYLE["INDENT"]
    return left, top + STYLE["UNREAD_OFFSET_Y"], size, size


def tooltip_caption_region(anchor_y):
    """OCR the first caption line without the page content below it."""
    left = SIDEBAR_WIDTH + STYLE["PREVIEW_EDGE"] + seat_px(2)
    return left, anchor_y + seat_px(2), seat_px(120), seat_px(17)


def is_menu_face(pixel):
    """The metal plate runs from a light grey at the top to a dark one below."""
    return max(pixel) - min(pixel) <= 2 and 33 <= pixel[0] <= 70


def is_menu_top(pixel, below):
    """The plate's dark top edge, over its lightest grey."""
    return max(pixel) <= 31 and max(below) - min(below) <= 2 and 52 <= below[0] <= 60


MENU_WIDTH = STYLE["WIDTH"]
MENU_ROW_HEIGHT = STYLE["ROW"]
MENU_TOOL_HEIGHT = STYLE["TOOLS"]
MENU_INSET = STYLE["OUTER"] + seat_px(1)
PINNED_ROW_SHIFT = PINNED_SIZE + GRID_GAP
FIRST_PINNED_TILE = (GRID_INSET + PINNED_SIZE // 2, TAB_LIST_TOP + PINNED_SIZE // 2)
SECOND_PINNED_TILE = (FIRST_PINNED_TILE[0] + PINNED_ROW_SHIFT, FIRST_PINNED_TILE[1])
# Exclude the icons, the selected row border, and the mostly empty list tail.
TAB_TITLE_STRIP = (seat_px(27), TAB_LIST_TOP + seat_px(4), SIDEBAR_WIDTH // 3 + 1, 3 * TAB_PITCH)
DOCUMENT_CROP = (PAGE_X + 4, PAGE_Y + 4, SCREEN_WIDTH - PAGE_X - 8, seat_px(270))
DOCUMENT_SESSION_CROP = (PAGE_X + seat_px(30), PAGE_Y + seat_px(130), seat_px(600), seat_px(52))
GROUP_CROP = (PAGE_X + seat_px(14), PAGE_Y + seat_px(14), seat_px(140), seat_px(160))


def menu_tool(anchor, index, count):
    x = anchor[0] + MENU_INSET + (2 * index + 1) * (MENU_WIDTH - 2 * MENU_INSET) // (2 * count)
    return x, anchor[1] + MENU_INSET + MENU_TOOL_HEIGHT // 2


DEFAULT_FOOTER = ("recently_closed", "history", "bookmarks")


def footer_button(control, enabled=DEFAULT_FOOTER):
    # The footer uses px_1 and gap_1; only the button width scales with text.
    index = enabled.index(control)
    return 4 + NAV_HEIGHT // 2 + index * (4 + NAV_HEIGHT), SCREEN_HEIGHT - NAV_HEIGHT // 2


PANEL_TABS = sidebar_button(0)
PANEL_REDDIT = sidebar_button(1)
# One visible tab panel: Tabs, hidden-panel picker, Add Panel, Settings.
HIDDEN_PANELS_BUTTON = sidebar_button(1)
SETTINGS_BUTTON = sidebar_button(3)
BOOKMARKS_BUTTON = footer_button("bookmarks")
BOTTOM_RECENT = footer_button("recently_closed")
BOTTOM_HISTORY = footer_button("history")
BOOKMARK_ROWS = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + 10 * TAB_PITCH)

# Use an explicit header control for checks that need the full History panel.
TOP_HISTORY_NAV_LAYOUT = "history panels add_tp sp-0 settings"
TOP_HISTORY_PREF = f'"sidebar.nav_layout" = "{TOP_HISTORY_NAV_LAYOUT}"\n'
TOP_HISTORY_BUTTON = sidebar_button(0)
BOOKMARKS_WITH_TOP_HISTORY = footer_button("bookmarks", ("recently_closed", "bookmarks"))
REDDIT_NEW_TAB = (SIDEBAR_WIDTH // 2, TAB_LIST_TOP + STYLE["NEW_TAB_BUTTON"] // 2)
TAB_LIST_REGION = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + 5 * TAB_PITCH)
TWO_TAB_REGION = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + 2 * TAB_PITCH)

# Shared search bar and History's clear row above the persistent footer.
FOOTER_TOP = SCREEN_HEIGHT - NAV_HEIGHT
SEARCH_HEIGHT = STYLE["SIDEBAR_SEARCH_HEIGHT"]
SEARCH_TOP = SIDEBAR_TOP + NAV_HEIGHT
SEARCH_BOTTOM = SEARCH_TOP + SEARCH_HEIGHT
SIDEBAR_SEARCH_CLICK = (SIDEBAR_WIDTH // 2, SEARCH_TOP + SEARCH_HEIGHT // 2)
SIDEBAR_SEARCH_REGION = (0, SEARCH_TOP, SIDEBAR_WIDTH, SEARCH_BOTTOM)
SIDEBAR_SEARCH_RESULTS = (0, SEARCH_BOTTOM + MARGIN, SIDEBAR_WIDTH, SEARCH_BOTTOM + 10 * TAB_PITCH)
HISTORY_SIDEBAR = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + seat_px(264))
HISTORY_ROWS = HISTORY_SIDEBAR
HISTORY_SEARCH_ROWS = (0, SEARCH_BOTTOM + MARGIN, SIDEBAR_WIDTH, HISTORY_SIDEBAR[3])
HISTORY_SEARCH_HEADER = (0, SEARCH_BOTTOM, SIDEBAR_WIDTH // 2, SEARCH_BOTTOM + TAB_PITCH)
HISTORY_CLEAR = (0, FOOTER_TOP - TAB_HEIGHT - seat_px(10), SIDEBAR_WIDTH, FOOTER_TOP)
HISTORY_CLEAR_CLICK = (SIDEBAR_WIDTH // 2, FOOTER_TOP - TAB_HEIGHT // 2 - MARGIN)
HISTORY_FAVICON_X = MARGIN + seat_px(7) + STYLE["FAVICON"] // 2
HISTORY_DAYS = (0, HISTORY_ROWS[1], SIDEBAR_WIDTH, FOOTER_TOP - TAB_PITCH)
HIDDEN_PANELS_ROWS = (0, TAB_LIST_TOP - MARGIN, SIDEBAR_WIDTH, TAB_LIST_TOP + 8 * TAB_PITCH)
RECENT_ROWS = (MARGIN, FOOTER_TOP - STYLE["NAV_PICKER_MAX_HEIGHT"], SIDEBAR_WIDTH - MARGIN, FOOTER_TOP)

# The audio icon is centered within the styled button on row one.
AUDIO_ICON_SIZE = STYLE["AUDIO_ICON_SIZE"]
AUDIO_BADGE_CLICK = (MARGIN + STYLE["TAB_PADDING"] + STYLE["FAVICON"] + STYLE["FAV_MARGIN"]
                     + STYLE["AUDIO_BUTTON"] // 2, FIRST_TAB_ROW[1])
AUDIO_BADGE = tuple(value + sign * AUDIO_ICON_SIZE // 2
                    for sign in (-1, 1) for value in AUDIO_BADGE_CLICK)
AUDIO_BACKGROUND = (AUDIO_BADGE[0] - 2, AUDIO_BADGE[1] - 2)

# Page-local fixtures. WPE uses the same text scale as the browser chrome.
ALPINE_RENAME = page_point(seat_px(120), seat_px(196))
# Input.html and the config view's first filtered row.
PROBE_FIELD = page_point(222, 268)
PROBE_LINK = page_point(102, 330)
PROBE_FIELD_TEXT = page_crop(22, 254, 424, 283)
PROBE_MARKER_START = (SCREEN_WIDTH - PAGE_INSET - seat_px(120), PAGE_Y + seat_px(40))
PROBE_MARKER_END = (SCREEN_WIDTH - PAGE_INSET - seat_px(41), PAGE_Y + seat_px(119))
PAGE_MIDDLE = (PAGE_X + (SCREEN_WIDTH - PAGE_X) // 2, 500)
SIDEBAR_EMPTY = (FIRST_TAB_ROW[0], 500)
SIDEBAR_HOVER = (FIRST_TAB_ROW[0], 300)

# The settings panel: a page list, then the picked page's content, centered and
# at most 720 wide with 24 of padding.
CONFIG_PAGES_WIDTH = seat_px(200)
CONFIG_PAGES = (PAGE_X, PAGE_Y, CONFIG_PAGES_WIDTH, seat_px(270))
_CONFIG_ROOM = SCREEN_WIDTH - PAGE_INSET - PAGE_X - CONFIG_PAGES_WIDTH
_CONFIG_COLUMN = min(seat_px(720), _CONFIG_ROOM)
CONFIG_LEFT = PAGE_X + CONFIG_PAGES_WIDTH + (_CONFIG_ROOM - _CONFIG_COLUMN) // 2 + seat_px(24)
CONFIG_RIGHT = CONFIG_LEFT + _CONFIG_COLUMN - 2 * seat_px(24)


def config_page_button(index):
    return PAGE_X + seat_px(60), PAGE_Y + seat_px(12 + 17 + 36 * index)


CONFIG_FILTER = (CONFIG_LEFT + seat_px(200), PAGE_Y + seat_px(92))
CONFIG_ROWS_TOP = PAGE_Y + seat_px(196)
CONFIG_ROW_ACTION = (CONFIG_RIGHT - seat_px(27), CONFIG_ROWS_TOP + seat_px(34))
# Table border and row padding; name and value share the remaining width 3:2
# after three gaps and the fixed type/action columns.
CONFIG_CELL_INSET = seat_px(12) + 1
CONFIG_CELL_GAP = seat_px(12)
CONFIG_FLEX_WIDTH = (CONFIG_RIGHT - CONFIG_LEFT - 2 * CONFIG_CELL_INSET
                     - 3 * CONFIG_CELL_GAP - seat_px(82 + 88))
CONFIG_VALUE_LEFT = CONFIG_LEFT + CONFIG_CELL_INSET + CONFIG_FLEX_WIDTH * 3 // 5 + CONFIG_CELL_GAP
CONFIG_VALUE_EDIT = (CONFIG_VALUE_LEFT + seat_px(37), CONFIG_ROW_ACTION[1])
# The search engines take two lines; Wikipedia starts the second.
CONFIG_GOOGLE_CHOICE = (CONFIG_VALUE_LEFT + seat_px(44), CONFIG_ROWS_TOP + seat_px(23))
CONFIG_WIKIPEDIA_CHOICE = (CONFIG_VALUE_LEFT + seat_px(14), CONFIG_ROWS_TOP + seat_px(51))
CONFIG_NAME_ROWS = (CONFIG_LEFT, CONFIG_ROWS_TOP, CONFIG_VALUE_LEFT - 5, SCREEN_HEIGHT - 20)
CONFIG_VALUE_RIGHT = CONFIG_VALUE_LEFT + CONFIG_FLEX_WIDTH * 2 // 5
CONFIG_VALUE_REGION = (CONFIG_VALUE_LEFT - 1, CONFIG_ROWS_TOP,
                       CONFIG_VALUE_RIGHT, CONFIG_ROWS_TOP + seat_px(57))
CONFIG_ERROR_REGION = (CONFIG_LEFT, CONFIG_ROWS_TOP, CONFIG_VALUE_LEFT - 5, CONFIG_ROWS_TOP + seat_px(130))
# The key of the first action found on the Shortcuts page.
SHORTCUT_SEARCH = CONFIG_FILTER
SHORTCUT_FIRST_KEY = (CONFIG_RIGHT - seat_px(38), PAGE_Y + seat_px(203))
SHORTCUT_ROWS = (CONFIG_LEFT, PAGE_Y + seat_px(76), CONFIG_RIGHT, SCREEN_HEIGHT - 20)
