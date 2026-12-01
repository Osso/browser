use super::{PrefEntry, PrefKind, PrefValueRef};

const POSITIONS: &[&str] = &["general", "btn", "start", "end"];

const fn toggle(name: &'static str, default: bool, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(default),
        description,
    }
}

const fn number(
    name: &'static str,
    default: i64,
    min: i64,
    max: i64,
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Int { min, max },
        default: PrefValueRef::Int(default),
        description,
    }
}

const fn choice(
    name: &'static str,
    default: &'static str,
    options: &'static [&'static str],
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Choice(options),
        default: PrefValueRef::Str(default),
        description,
    }
}

pub(super) static ENTRIES: &[PrefEntry] = &[
    toggle(
        "keybindings.selectActiveTabFirst",
        true,
        "Select the active tab on the first keyboard selection step.",
    ),
    toggle(
        "keybindings.selectCyclic",
        false,
        "Wrap keyboard selection around the ends of the tab list.",
    ),
    toggle(
        "sidebar.selection_count",
        true,
        "Show the number of selected sidebar items.",
    ),
    toggle(
        "mouse.autoMenuMultiSel",
        true,
        "Open the tab menu when releasing the right button after a selection sweep.",
    ),
    toggle(
        "mouse.ctrlSelAct",
        true,
        "Include the active tab in a new Ctrl-click selection of the same type.",
    ),
    toggle(
        "mouse.shiftSelAct",
        true,
        "Start a new Shift-click range at the active tab when it is shown.",
    ),
    toggle(
        "mouse.scrollThroughTabsSkipDiscarded",
        true,
        "Skip unloaded tabs when cycling with the wheel.",
    ),
    toggle(
        "mouse.tabsSecondClickActPrevNoUnload",
        true,
        "Skip unloaded tabs when clicking the active tab to go back.",
    ),
    choice(
        "mouse.tabPinnedMiddleClick",
        "discard",
        &[
            "close",
            "discard",
            "discard_or_close",
            "duplicate",
            "unpin",
            "none",
        ],
        "Action for middle-clicking a pinned tab.",
    ),
    choice(
        "mouse.tabMiddleClickCtrl",
        "discard",
        MODIFIER_MIDDLE,
        "Action for Ctrl+middle-click on a tab.",
    ),
    choice(
        "mouse.tabMiddleClickShift",
        "duplicate",
        MODIFIER_MIDDLE,
        "Action for Shift+middle-click on a tab.",
    ),
    choice(
        "mouse.hScrollAction",
        "none",
        &["switch_panels", "switch_act_tabs", "none"],
        "Horizontal wheel action in the sidebar.",
    ),
    toggle(
        "mouse.onePanelSwitchPerScroll",
        false,
        "Limit each horizontal gesture to one panel switch in the same direction.",
    ),
    toggle(
        "mouse.wheelAccumulationX",
        true,
        "Combine small horizontal wheel deltas.",
    ),
    toggle(
        "mouse.wheelAccumulationY",
        true,
        "Combine small vertical wheel deltas.",
    ),
    number(
        "mouse.navSwitchPanelsDelay",
        128,
        0,
        5000,
        "Minimum interval between panel switches, in milliseconds.",
    ),
    choice(
        "mouse.scrollThroughTabs",
        "none",
        &["panel", "global", "psp", "psg", "none"],
        "Vertical wheel action: panel, global, or preselect within a panel (psp) or globally (psg).",
    ),
    toggle(
        "mouse.scrollThroughTabsGlobPinIsolate",
        false,
        "Skip globally pinned tabs when cycling over the tab list.",
    ),
    toggle(
        "mouse.scrollThroughVisibleTabs",
        true,
        "Do not cycle to descendants hidden in folded branches.",
    ),
    toggle(
        "mouse.scrollThroughTabsExceptOverflow",
        true,
        "Scroll the list normally when its content overflows.",
    ),
    toggle(
        "mouse.scrollThroughTabsCyclic",
        false,
        "Wrap from the last tab to the first and vice versa.",
    ),
    number(
        "mouse.scrollThroughTabsScrollArea",
        0,
        -1000,
        1000,
        "Reserve pixels on the right (positive) or left (negative) for normal scrolling.",
    ),
    toggle(
        "mouse.scrollThroughTabsPreselAct",
        false,
        "Start preselection on the active tab.",
    ),
    number(
        "mouse.scrollThroughTabsPreselDelay",
        0,
        0,
        5000,
        "Minimum interval between wheel preselection steps, in milliseconds.",
    ),
    toggle(
        "mouse.multipleMiddleClose",
        false,
        "Hold the middle button and sweep across tab rows to close a range on release.",
    ),
    number(
        "mouse.longClickDelay",
        500,
        0,
        5000,
        "Time to hold a tab to trigger its long-click action, in milliseconds.",
    ),
    toggle(
        "mouse.wheelThreshold",
        false,
        "Require a minimum touchpad delta before a wheel action.",
    ),
    number(
        "mouse.wheelThresholdX",
        10,
        0,
        1000,
        "Touchpad threshold for horizontal wheel gestures.",
    ),
    number(
        "mouse.wheelThresholdY",
        60,
        0,
        1000,
        "Touchpad threshold for vertical wheel gestures.",
    ),
    choice(
        "mouse.tabDoubleClick",
        "none",
        &[
            "reload",
            "duplicate",
            "dup_child",
            "pin",
            "mute",
            "clear_cookies",
            "exp",
            "new_after",
            "new_child",
            "close",
            "edit_title",
            "none",
        ],
        "Action for double-clicking a tab.",
    ),
    toggle(
        "mouse.tabsSecondClickActPrev",
        false,
        "Click the active tab to return to the previous active tab.",
    ),
    toggle(
        "mouse.tabsSecondClickActPrevPanelOnly",
        false,
        "Limit active-tab click switching to the current panel.",
    ),
    toggle(
        "mouse.activateOnMouseUp",
        true,
        "Activate a tab on button release rather than on press.",
    ),
    toggle(
        "mouse.tabCloseOnMouseUp",
        true,
        "Close a tab with the close button on release rather than on press.",
    ),
    choice(
        "mouse.tabLongLeftClick",
        "none",
        LONG_ACTIONS,
        "Action for holding the left button on a tab.",
    ),
    choice(
        "mouse.tabLongRightClick",
        "none",
        LONG_ACTIONS,
        "Action for holding the right button on a tab.",
    ),
    choice(
        "mouse.tabMiddleClick",
        "close",
        &[
            "close",
            "discard",
            "discard_or_close",
            "duplicate",
            "dup_child",
            "none",
        ],
        "Action for middle-clicking an unpinned tab.",
    ),
    choice(
        "mouse.tabCloseMiddleClick",
        "close",
        &["close", "discard", "discard_or_close"],
        "Action for middle-clicking the close button.",
    ),
    choice(
        "mouse.tabsPanelLeftClickAction",
        "none",
        &["prev", "expand", "parent", "tab", "none"],
        "Action for clicking empty space in the tabs panel.",
    ),
    choice(
        "mouse.tabsPanelLeftClickTabPos",
        "general",
        POSITIONS,
        "New tab position for a left click on empty panel space.",
    ),
    choice(
        "mouse.tabsPanelDoubleClickAction",
        "tab",
        &["collapse", "tab", "undo", "none"],
        "Action for double-clicking empty space in the tabs panel.",
    ),
    choice(
        "mouse.tabsPanelDoubleClickTabPos",
        "general",
        POSITIONS,
        "New tab position for a double-click on empty panel space.",
    ),
    choice(
        "mouse.tabsPanelRightClickAction",
        "menu",
        &["next", "expand", "parent", "menu", "none"],
        "Action for right-clicking empty space in the tabs panel.",
    ),
    choice(
        "mouse.tabsPanelMiddleClickAction",
        "tab",
        &["rm_act_tab", "tab", "undo", "none"],
        "Action for middle-clicking empty space in the tabs panel.",
    ),
    choice(
        "mouse.tabsPanelMiddleClickTabPos",
        "general",
        POSITIONS,
        "New tab position for a middle click on empty panel space.",
    ),
    choice(
        "mouse.newTabMiddleClickAction",
        "new_child",
        &["new_child", "reopen"],
        "Middle-click the new-tab button to open a child or apply the button URL or container to the active tab.",
    ),
    choice(
        "mouse.navActTabsPanelLeftClickAction",
        "none",
        &["scroll", "new_tab", "none"],
        "Action for clicking the already active tab panel button.",
    ),
    choice(
        "mouse.navActTabsPanelLeftClickTabPos",
        "general",
        POSITIONS,
        "New tab position for a click on the active panel button.",
    ),
    choice(
        "mouse.navTabsPanelMidClickAction",
        "discard",
        &[
            "rm_act_tab",
            "rm_all",
            "rm_rmp",
            "discard",
            "hide",
            "bookmark",
            "bkm_rmp",
            "convert",
            "conv_hide",
            "none",
        ],
        "Action for middle-clicking a tab panel button.",
    ),
    choice(
        "mouse.navBookmarksPanelMidClickAction",
        "none",
        &["convert", "none"],
        "Action for middle-clicking a Bookmarks panel button.",
    ),
    toggle(
        "keybindings.loopPanelsIgnoreHidden",
        false,
        "Skip hidden panels when looping through panels with a shortcut.",
    ),
    choice(
        "keybindings.kbNewTabInPanelPos",
        "general",
        POSITIONS,
        "Position for a new tab opened with the new-tab-on-panel shortcut.",
    ),
];

const MODIFIER_MIDDLE: &[&str] = &[
    "discard",
    "discard_or_close",
    "duplicate",
    "dup_child",
    "edit_title",
    "none",
];

const LONG_ACTIONS: &[&str] = &[
    "reload",
    "discard",
    "edit_title",
    "duplicate",
    "dup_child",
    "pin",
    "mute",
    "clear_cookies",
    "new_after",
    "new_child",
    "none",
];
