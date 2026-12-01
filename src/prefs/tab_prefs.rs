use super::{PrefEntry, PrefKind, PrefValueRef};

const ENDS: &[&str] = &["start", "end"];
const NEW_TAB: &[&str] = &[
    "start",
    "end",
    "before",
    "after",
    "first_child",
    "last_child",
    "none",
];
const OPENER: &[&str] = &[
    "before",
    "sibling",
    "first_child",
    "last_child",
    "start",
    "end",
    "default",
    "none",
];

const fn toggle(name: &'static str, default: bool, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(default),
        description,
    }
}

const fn choice(
    name: &'static str,
    options: &'static [&'static str],
    default: &'static str,
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Choice(options),
        default: PrefValueRef::Str(default),
        description,
    }
}

pub(super) static TAB_PREFS: &[PrefEntry] = &[
    toggle(
        "tabs.close_folded_branch",
        true,
        "Close a folded tab's branch when its parent tab is closed.",
    ),
    choice(
        "tabs.move_new_tab_pin",
        ENDS,
        "start",
        "Place tabs opened by a pinned tab at the start or end of the panel.",
    ),
    choice(
        "tabs.move_new_tab_parent",
        OPENER,
        "last_child",
        "Place a page-opened tab relative to its opener. None uses the general rule.",
    ),
    toggle(
        "tabs.move_new_tab_parent_indent",
        false,
        "Indent a page-opened tab under its opener when using default placement.",
    ),
    toggle(
        "tabs.move_new_tab_parent_active_panel",
        false,
        "Use the opener's placement only when it is in the selected panel.",
    ),
    choice(
        "tabs.move_new_tab_button",
        NEW_TAB,
        "end",
        "Place tabs from the sidebar new-tab button.",
    ),
    choice(
        "tabs.move_new_tab_button_active_pin",
        ENDS,
        "start",
        "Button placement for relative positions when the active tab is pinned.",
    ),
    choice(
        "tabs.move_new_tab",
        NEW_TAB,
        "end",
        "Place other new tabs, including Ctrl+T.",
    ),
    choice(
        "tabs.move_new_tab_active_pin",
        ENDS,
        "start",
        "General placement for relative positions when the active tab is pinned.",
    ),
];
