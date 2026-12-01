"""Scale-1 browser geometry for the default 1280×720 private seat.

Read the shared Rust style tokens at import time. Values not exposed as
style tokens mirror the small layout offsets in toolbar.rs, sidebar.rs,
history_panel.rs and config_page.rs. Fixture positions are page-local.
"""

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


# Seat clicks and screenshot crops use integer pixels at scale 1. Keep the
# precision of the Rust arithmetic until all expressions have been evaluated.
STYLE = {name: round(value) for name, value in style_constants().items()}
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
PAGE_BORDER = STYLE["PAGE_BORDER"]
PAGE_INSET = STYLE["PAGE_GAP"] + PAGE_BORDER
PAGE_X, PAGE_Y = SIDEBAR_WIDTH + PAGE_INSET, TOOLBAR_HEIGHT + PAGE_INSET
PAGE_ORIGIN = (PAGE_X, PAGE_Y)


def page_point(x, y):
    return PAGE_X + x, PAGE_Y + y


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
# Security icon 20px, followed by an 8px gap. Include one pixel before the text.
ADDRESS_TEXT_LEFT = ADDRESS_LEFT + STYLE["ADDRESS_PADDING"] + 20 + 8 - 1
# OCR only the text-bearing interior; the focused capsule edge looks like ')'.
ADDRESS_REGION = (ADDRESS_TEXT_LEFT, ADDRESS_TOP + 2,
                  ADDRESS_RIGHT - STYLE["ADDRESS_RADIUS"], ADDRESS_BOTTOM - 2)
ADDRESS_CLICK = ((ADDRESS_LEFT + ADDRESS_RIGHT) // 2, TOOLBAR_CENTER_Y)
STAR_SIZE = ADDRESS_HEIGHT - 2
STAR_X = ADDRESS_RIGHT - STYLE["ADDRESS_PADDING"] - STAR_SIZE // 2
BOOKMARK_STAR = (STAR_X, TOOLBAR_CENTER_Y)
BOOKMARK_STAR_REGION = (STAR_X - STAR_SIZE // 2, ADDRESS_TOP,
                        STAR_X + STAR_SIZE // 2, ADDRESS_BOTTOM)
# Match the clamped popup at the mouse position (bookmark_menu.rs).
BOOKMARK_MENU_WIDTH = 218
BOOKMARK_EDITOR_WIDTH = 320
BOOKMARK_POPUP_MAX_HEIGHT = 302
BOOKMARK_MENU_ROW_HEIGHT = 29


def bookmark_menu_item(bounds, index):
    left, top, right, _ = bounds
    return (left + right) // 2, top + index * BOOKMARK_MENU_ROW_HEIGHT + BOOKMARK_MENU_ROW_HEIGHT // 2


def bookmark_popup(anchor, *, editor=False):
    width = BOOKMARK_EDITOR_WIDTH if editor else BOOKMARK_MENU_WIDTH
    x = min(anchor[0], SCREEN_WIDTH - width)
    y = min(anchor[1], SCREEN_HEIGHT - BOOKMARK_POPUP_MAX_HEIGHT)
    height = 225 if editor else 205
    return x + 5, y + 5, x + width - 5, y + height
# Dropdown offset +3px, then 1px border and 4px padding before its rows.
SUGGESTION_TOP = ADDRESS_BOTTOM + 3
SUGGESTION_ROWS_TOP = SUGGESTION_TOP + 5


def suggestion_crop(index, width=385):
    top = SUGGESTION_ROWS_TOP + index * SUGGESTION_HEIGHT
    return (ADDRESS_TEXT_LEFT, top + 2,
            min(ADDRESS_TEXT_LEFT + width, ADDRESS_RIGHT), top + SUGGESTION_HEIGHT - 2)


SEARCH_ROW = suggestion_crop(0)
HISTORY_ROW = suggestion_crop(1)
SUGGESTIONS = (ADDRESS_TEXT_LEFT, SUGGESTION_TOP, ADDRESS_RIGHT,
               SUGGESTION_ROWS_TOP + 5 * SUGGESTION_HEIGHT)

# Sidebar navigation and unpinned rows (no pinned tabs in these tests).
TAB_LIST_TOP = SIDEBAR_TOP + NAV_HEIGHT + MARGIN
TAB_PITCH = TAB_HEIGHT + MARGIN


def tab_row(index):
    return SIDEBAR_WIDTH * 5 // 13, TAB_LIST_TOP + index * TAB_PITCH + TAB_HEIGHT // 2


def sidebar_button(index, *, right=False):
    x = GRID_INSET + NAV_BUTTON // 2 + index * (NAV_BUTTON + GRID_GAP)
    if right:
        x = SIDEBAR_WIDTH - MARGIN - NAV_BUTTON // 2 - index * (
            NAV_BUTTON + 2 * GRID_GAP + STYLE["NAV_CONTROL_SPACER"])
    return x, SIDEBAR_TOP + NAV_HEIGHT // 2


FIRST_TAB_ROW = tab_row(0)
SECOND_TAB_ROW = tab_row(1)
PANEL_TABS = sidebar_button(0)
PANEL_REDDIT = sidebar_button(1)
# Default empty profile: Tabs, hidden-panels toggle, then Bookmarks.
BOOKMARKS_BUTTON = sidebar_button(2)
BOOKMARK_ROWS = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + 10 * TAB_PITCH)
SETTINGS_BUTTON = sidebar_button(0, right=True)
CLOCK = sidebar_button(1, right=True)
REDDIT_NEW_TAB = (SIDEBAR_WIDTH // 2, TAB_LIST_TOP + STYLE["NEW_TAB_BUTTON"] // 2)
TAB_LIST_REGION = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + 5 * TAB_PITCH)
TWO_TAB_REGION = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + 2 * TAB_PITCH)

# History panel's fixed 30px filter and bottom clear-history row.
HISTORY_FILTER_HEIGHT = 30
HISTORY_FILTER = (SIDEBAR_WIDTH // 2, TAB_LIST_TOP + HISTORY_FILTER_HEIGHT // 2)
HISTORY_SIDEBAR = (0, TAB_LIST_TOP, SIDEBAR_WIDTH, TAB_LIST_TOP + 264)
HISTORY_ROWS = (0, TAB_LIST_TOP + HISTORY_FILTER_HEIGHT + 2 * MARGIN,
                SIDEBAR_WIDTH, HISTORY_SIDEBAR[3])
HISTORY_CLEAR = (0, SCREEN_HEIGHT - TAB_HEIGHT - 10, SIDEBAR_WIDTH, SCREEN_HEIGHT)
HISTORY_CLEAR_CLICK = (SIDEBAR_WIDTH // 2, SCREEN_HEIGHT - TAB_HEIGHT // 2 - MARGIN)

# Audio button icon is 12px, centered within the styled button on row one.
AUDIO_ICON_SIZE = 12
AUDIO_BADGE_CLICK = (MARGIN + STYLE["TAB_PADDING"] + STYLE["FAVICON"] + STYLE["FAV_MARGIN"]
                     + STYLE["AUDIO_BUTTON"] // 2, FIRST_TAB_ROW[1])
AUDIO_BADGE = tuple(value + sign * AUDIO_ICON_SIZE // 2
                    for sign in (-1, 1) for value in AUDIO_BADGE_CLICK)
AUDIO_BACKGROUND = (AUDIO_BADGE[0] - 2, AUDIO_BADGE[1] - 2)

# Page-local fixtures: input.html and the config view's first filtered row.
PROBE_FIELD = page_point(222, 268)
PROBE_LINK = page_point(102, 330)
PROBE_FIELD_TEXT = page_crop(22, 254, 424, 283)
PROBE_MARKER_START = (SCREEN_WIDTH - PAGE_INSET - 120, PAGE_Y + 40)
PROBE_MARKER_END = (SCREEN_WIDTH - PAGE_INSET - 41, PAGE_Y + 119)
PAGE_MIDDLE = (PAGE_X + (SCREEN_WIDTH - PAGE_X) // 2, 500)
SIDEBAR_EMPTY = (FIRST_TAB_ROW[0], 500)
SIDEBAR_HOVER = (FIRST_TAB_ROW[0], 300)

CONFIG_FILTER = page_point(240, 32)
CONFIG_ROW_ACTION = (SCREEN_WIDTH - 43, PAGE_Y + 165)
# Page padding, table border and row padding; name and value share the
# remaining width 3:2 after three gaps and the fixed type/action columns.
CONFIG_CELL_INSET = 16 + 1 + 12
CONFIG_CELL_GAP = 12
CONFIG_FLEX_WIDTH = (SCREEN_WIDTH - PAGE_X - PAGE_INSET - 2 * CONFIG_CELL_INSET
                     - 3 * CONFIG_CELL_GAP - 82 - 88)
CONFIG_VALUE_LEFT = PAGE_X + CONFIG_CELL_INSET + CONFIG_FLEX_WIDTH * 3 // 5 + CONFIG_CELL_GAP
CONFIG_VALUE_EDIT = (CONFIG_VALUE_LEFT + 37, CONFIG_ROW_ACTION[1])
CONFIG_GOOGLE_CHOICE = (CONFIG_VALUE_LEFT + 44, CONFIG_ROW_ACTION[1])
CONFIG_WIKIPEDIA_CHOICE = (CONFIG_VALUE_LEFT + 168, CONFIG_ROW_ACTION[1])
CONFIG_NAME_ROWS = (PAGE_X + 16, PAGE_Y + 137, CONFIG_VALUE_LEFT - 5, SCREEN_HEIGHT - 20)
CONFIG_VALUE_REGION = (CONFIG_VALUE_LEFT - 1, PAGE_Y + 137, CONFIG_VALUE_LEFT + 314, PAGE_Y + 194)
CONFIG_ERROR_REGION = page_crop(16, 137, 480, 230)
