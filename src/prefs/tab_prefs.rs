use super::{PrefEntry, PrefKind, PrefValueRef};

const ENDS: &[&str] = &["start", "end"];
const MODIFIERS: &[&str] = &["none", "alt", "shift", "ctrl"];
const LIMITS: &[&str] = &["none", "1", "2", "3", "4", "5"];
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

const fn milliseconds(name: &'static str, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Int {
            min: 0,
            max: i64::MAX,
        },
        default: PrefValueRef::Int(750),
        description,
    }
}

pub(super) static TAB_PREFS: &[PrefEntry] = &[
    choice(
        "tabs.dnd_outside",
        &["win", "data"],
        "win",
        "Move tabs dropped over the page or outside the browser window into a new window. Data mode leaves the source window unchanged.",
    ),
    PrefEntry {
        name: "tabs.dnd_outside_delay",
        kind: PrefKind::Int { min: 0, max: 5000 },
        default: PrefValueRef::Int(350),
        description: "Minimum milliseconds before a drag can create a new window.",
    },
    PrefEntry {
        name: "tabs.update_delay",
        kind: PrefKind::Int { min: 0, max: 5000 },
        default: PrefValueRef::Int(150),
        description: "Milliseconds to coalesce bursts of tab title, icon and audio updates.",
    },
    choice(
        "tabs.switch_panel_after_activation",
        &["always", "mouseleave", "never"],
        "always",
        "Switch to the activated tab's panel immediately, when the pointer leaves, or never.",
    ),
    choice(
        "tabs.scroll_after_activation",
        &["always", "mouseleave", "never"],
        "always",
        "Reveal the activated regular tab immediately, when the pointer leaves, or never.",
    ),
    toggle(
        "tabs.follow_active_after_move",
        false,
        "Switch to the destination panel when moving the active tab.",
    ),
    PrefEntry {
        name: "tabs.switch_delay",
        kind: PrefKind::Int {
            min: 0,
            max: 60_000,
        },
        default: PrefValueRef::Int(0),
        description: "Minimum time in milliseconds between relative tab activations.",
    },
    choice(
        "tabs.pinned_position",
        &["top", "panel", "left", "right"],
        "top",
        "Place pins above all panels, inside their own panel, or in a side column.",
    ),
    toggle(
        "tabs.pinned_list",
        false,
        "Show pinned titles in a list for top and per-panel pins.",
    ),
    toggle(
        "tabs.pinned_auto_group",
        false,
        "Group new page-opened tabs under a linked group when their opener is pinned.",
    ),
    PrefEntry {
        name: "tabs.reload_limit",
        kind: PrefKind::Int { min: 1, max: 256 },
        default: PrefValueRef::Int(5),
        description: "Maximum number of simultaneous tab reloads per window.",
    },
    toggle(
        "tabs.reload_limit_notice",
        true,
        "Show a stoppable progress notice when reloading tabs in batches.",
    ),
    toggle(
        "tabs.pinned_no_unload",
        false,
        "Protect pinned tabs from bulk unloading.",
    ),
    toggle(
        "tabs.pinned_no_unload_explicit",
        true,
        "Apply pinned protection to explicit Unload actions as well.",
    ),
    PrefEntry {
        name: "tabs.auto_sleep_minutes",
        kind: PrefKind::Int {
            min: 0,
            max: i32::MAX as i64,
        },
        default: PrefValueRef::Int(60),
        description: "Minutes before an eligible background tab sleeps. Set 0 to disable.",
    },
    toggle(
        "tabs.discard_folded",
        false,
        "Unload inactive descendants after folding their branch.",
    ),
    PrefEntry {
        name: "tabs.discard_folded_delay",
        kind: PrefKind::Int { min: 0, max: 86400 },
        default: PrefValueRef::Int(0),
        description: "Delay before unloading the descendants of a folded branch.",
    },
    choice(
        "tabs.discard_folded_delay_unit",
        &["ms", "sec", "min"],
        "sec",
        "Unit for the delay before folded descendants unload.",
    ),
    choice(
        "tabs.group_layout",
        &["grid", "list"],
        "grid",
        "Display group-page tabs in a grid or a vertical list.",
    ),
    toggle(
        "tabs.show_new_group_config",
        true,
        "Ask for a title and confirmation when grouping tabs.",
    ),
    toggle(
        "tabs.dnd_activate",
        true,
        "Activate the tab under a drag after a delay.",
    ),
    milliseconds(
        "tabs.dnd_activate_delay",
        "Milliseconds before drag hover activates a tab.",
    ),
    choice(
        "tabs.dnd_activate_modifier",
        MODIFIERS,
        "none",
        "Modifier that skips the drag activation delay.",
    ),
    choice(
        "tabs.dnd_expand",
        &["pointer", "hover", "none"],
        "pointer",
        "Toggle branches while dragging on the indent side, anywhere inside the row, or never.",
    ),
    milliseconds(
        "tabs.dnd_expand_delay",
        "Milliseconds before drag hover toggles a branch.",
    ),
    choice(
        "tabs.dnd_expand_modifier",
        MODIFIERS,
        "none",
        "Modifier that skips the drag expansion delay.",
    ),
    choice(
        "tabs.dnd_tab_to_panel_position",
        ENDS,
        "end",
        "Place drops on panel buttons at the panel's start or end.",
    ),
    toggle(
        "tabs.tree",
        true,
        "Arrange tabs as a tree. Turning this off removes existing branch links.",
    ),
    choice(
        "tabs.tree_limit",
        LIMITS,
        "none",
        "Maximum tab indentation depth.",
    ),
    toggle(
        "tabs.level_dots",
        true,
        "Mark each indentation level with a dot.",
    ),
    toggle(
        "tabs.auto_fold",
        false,
        "Fold other branches of the same depth when a branch expands.",
    ),
    choice(
        "tabs.auto_fold_except",
        LIMITS,
        "none",
        "Keep this many recently used branches open alongside an expanded branch.",
    ),
    toggle(
        "tabs.auto_expand",
        false,
        "Expand a folded parent when it becomes active from outside its branch.",
    ),
    toggle(
        "tabs.auto_expand_on_new",
        false,
        "Expand folded ancestors when a new child opens.",
    ),
    toggle(
        "tabs.sticky_active_tab",
        false,
        "Show the active tab at the edge of the list when it is off-screen.",
    ),
    toggle(
        "tabs.sticky_ancestors",
        false,
        "Show off-screen ancestors of the active tab at the edge of the list.",
    ),
    choice(
        "tabs.sticky_ancestors_limit",
        LIMITS,
        "3",
        "Maximum number of sticky ancestors.",
    ),
    choice(
        "tabs.sticky_ancestors_layout",
        &["col", "row"],
        "col",
        "Stack sticky ancestors vertically or in one row.",
    ),
    choice(
        "tabs.remove_children",
        &["all", "folded", "none"],
        "folded",
        "Close children with their parent: all, folded branches only, or none.",
    ),
    choice(
        "tabs.remove_outdent",
        &["branch", "first_child"],
        "branch",
        "Lift every child branch or make the first child their parent.",
    ),
    toggle(
        "tabs.auto_group_on_close",
        false,
        "Replace a closing expanded parent with a named group when its children stay open.",
    ),
    toggle(
        "tabs.auto_group_on_close_root_only",
        false,
        "Only group the children of closing top-level tabs.",
    ),
    toggle(
        "tabs.auto_group_on_close_mouse_only",
        false,
        "Only group when the close originates from the tab row.",
    ),
    toggle(
        "tabs.sort_groups_first",
        true,
        "Keep tab groups before normal tabs when sorting.",
    ),
    toggle(
        "tabs.ignore_folded_parent",
        false,
        "Apply opener placement to the parent of a folded opener.",
    ),
    choice(
        "tabs.warn_on_multi_close",
        &["any", "collapsed", "none"],
        "collapsed",
        "Confirm closes of multiple tabs: any, those containing hidden descendants, or none.",
    ),
    choice(
        "tabs.activate_after_closing",
        &["prev_act", "next", "prev", "none"],
        "next",
        "Select the previously active, next, or previous tab after close; none uses native adjacent selection.",
    ),
    toggle(
        "tabs.activate_after_closing_stay_in_panel",
        false,
        "Prefer a hidden tab in the current panel over leaving the panel.",
    ),
    toggle(
        "tabs.activate_after_closing_global",
        false,
        "Use all panels for previously active close selection.",
    ),
    toggle(
        "tabs.activate_after_closing_no_folded",
        true,
        "Skip folded descendants when finding the next active tab.",
    ),
    toggle(
        "tabs.activate_after_closing_no_discarded",
        true,
        "Prefer loaded tabs for close succession when any are available.",
    ),
    toggle(
        "tabs.activate_last_on_panel_switch_loaded_only",
        true,
        "Restore a loaded tab, without waking unloaded tabs, when switching panels.",
    ),
    toggle(
        "tabs.activate_last_on_panel_switch",
        true,
        "Restore the last active tab when switching panels.",
    ),
    toggle(
        "tabs.auto_scroll_to_new_tab",
        true,
        "Scroll to a new tab in the visible panel.",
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
