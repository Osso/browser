use super::{PrefEntry, boolean, choice, integer};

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

const fn milliseconds(name: &'static str, description: &'static str) -> PrefEntry {
    integer(name, 750, 0, i64::MAX, description)
}

pub(super) static TAB_PREFS: &[PrefEntry] = &[
    choice(
        "tabs.dnd_outside",
        "win",
        &["win", "data"],
        "Move tabs dropped over the page or outside the browser window into a new window. Data mode leaves the source window unchanged.",
    ),
    integer(
        "tabs.dnd_outside_delay",
        350,
        0,
        5000,
        "Minimum milliseconds before a drag can create a new window.",
    ),
    integer(
        "tabs.update_delay",
        150,
        0,
        5000,
        "Milliseconds to coalesce bursts of tab title, icon and audio updates.",
    ),
    choice(
        "tabs.switch_panel_after_activation",
        "always",
        &["always", "mouseleave", "never"],
        "Switch to the activated tab's panel immediately, when the pointer leaves, or never.",
    ),
    choice(
        "tabs.scroll_after_activation",
        "always",
        &["always", "mouseleave", "never"],
        "Reveal the activated regular tab immediately, when the pointer leaves, or never.",
    ),
    boolean(
        "tabs.follow_active_after_move",
        false,
        "Switch to the destination panel when moving the active tab.",
    ),
    integer(
        "tabs.switch_delay",
        0,
        0,
        60_000,
        "Minimum time in milliseconds between relative tab activations.",
    ),
    choice(
        "tabs.pinned_position",
        "top",
        &["top", "panel", "left", "right"],
        "Place pins above all panels, inside their own panel, or in a side column.",
    ),
    boolean(
        "tabs.pinned_list",
        false,
        "Show pinned titles in a list for top and per-panel pins.",
    ),
    boolean(
        "tabs.pinned_auto_group",
        false,
        "Group new page-opened tabs under a linked group when their opener is pinned.",
    ),
    integer(
        "tabs.reload_limit",
        5,
        1,
        256,
        "Maximum number of simultaneous tab reloads per window.",
    ),
    boolean(
        "tabs.reload_limit_notice",
        true,
        "Show a stoppable progress notice when reloading tabs in batches.",
    ),
    boolean(
        "tabs.pinned_no_unload",
        false,
        "Protect pinned tabs from bulk unloading.",
    ),
    boolean(
        "tabs.pinned_no_unload_explicit",
        true,
        "Apply pinned protection to explicit Unload actions as well.",
    ),
    integer(
        "tabs.auto_sleep_minutes",
        60,
        0,
        i32::MAX as i64,
        "Minutes before an eligible background tab sleeps. Set 0 to disable.",
    ),
    boolean(
        "tabs.discard_folded",
        false,
        "Unload inactive descendants after folding their branch.",
    ),
    integer(
        "tabs.discard_folded_delay",
        0,
        0,
        86400,
        "Delay before unloading the descendants of a folded branch.",
    ),
    choice(
        "tabs.discard_folded_delay_unit",
        "sec",
        &["ms", "sec", "min"],
        "Unit for the delay before folded descendants unload.",
    ),
    choice(
        "tabs.group_layout",
        "grid",
        &["grid", "list"],
        "Display group-page tabs in a grid or a vertical list.",
    ),
    boolean(
        "tabs.show_new_group_config",
        true,
        "Ask for a title and confirmation when grouping tabs.",
    ),
    boolean(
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
        "none",
        MODIFIERS,
        "Modifier that skips the drag activation delay.",
    ),
    choice(
        "tabs.dnd_expand",
        "pointer",
        &["pointer", "hover", "none"],
        "Toggle branches while dragging on the indent side, anywhere inside the row, or never.",
    ),
    milliseconds(
        "tabs.dnd_expand_delay",
        "Milliseconds before drag hover toggles a branch.",
    ),
    choice(
        "tabs.dnd_expand_modifier",
        "none",
        MODIFIERS,
        "Modifier that skips the drag expansion delay.",
    ),
    choice(
        "tabs.dnd_tab_to_panel_position",
        "end",
        ENDS,
        "Place drops on panel buttons at the panel's start or end.",
    ),
    boolean(
        "tabs.tree",
        true,
        "Arrange tabs as a tree. Turning this off removes existing branch links.",
    ),
    choice(
        "tabs.tree_limit",
        "none",
        LIMITS,
        "Maximum tab indentation depth.",
    ),
    boolean(
        "tabs.level_dots",
        true,
        "Mark each indentation level with a dot.",
    ),
    boolean(
        "tabs.auto_fold",
        false,
        "Fold other branches of the same depth when a branch expands.",
    ),
    choice(
        "tabs.auto_fold_except",
        "none",
        LIMITS,
        "Keep this many recently used branches open alongside an expanded branch.",
    ),
    boolean(
        "tabs.auto_expand",
        false,
        "Expand a folded parent when it becomes active from outside its branch.",
    ),
    boolean(
        "tabs.auto_expand_on_new",
        false,
        "Expand folded ancestors when a new child opens.",
    ),
    boolean(
        "tabs.sticky_active_tab",
        false,
        "Show the active tab at the edge of the list when it is off-screen.",
    ),
    boolean(
        "tabs.sticky_ancestors",
        false,
        "Show off-screen ancestors of the active tab at the edge of the list.",
    ),
    choice(
        "tabs.sticky_ancestors_limit",
        "3",
        LIMITS,
        "Maximum number of sticky ancestors.",
    ),
    choice(
        "tabs.sticky_ancestors_layout",
        "col",
        &["col", "row"],
        "Stack sticky ancestors vertically or in one row.",
    ),
    choice(
        "tabs.remove_children",
        "folded",
        &["all", "folded", "none"],
        "Close children with their parent: all, folded branches only, or none.",
    ),
    choice(
        "tabs.remove_outdent",
        "branch",
        &["branch", "first_child"],
        "Lift every child branch or make the first child their parent.",
    ),
    boolean(
        "tabs.auto_group_on_close",
        false,
        "Replace a closing expanded parent with a named group when its children stay open.",
    ),
    boolean(
        "tabs.auto_group_on_close_root_only",
        false,
        "Only group the children of closing top-level tabs.",
    ),
    boolean(
        "tabs.auto_group_on_close_mouse_only",
        false,
        "Only group when the close originates from the tab row.",
    ),
    boolean(
        "tabs.sort_groups_first",
        true,
        "Keep tab groups before normal tabs when sorting.",
    ),
    boolean(
        "tabs.ignore_folded_parent",
        false,
        "Apply opener placement to the parent of a folded opener.",
    ),
    choice(
        "tabs.warn_on_multi_close",
        "collapsed",
        &["any", "collapsed", "none"],
        "Confirm closes of multiple tabs: any, those containing hidden descendants, or none.",
    ),
    choice(
        "tabs.activate_after_closing",
        "next",
        &["prev_act", "next", "prev", "none"],
        "Select the previously active, next, or previous tab after close; none uses native adjacent selection.",
    ),
    boolean(
        "tabs.activate_after_closing_stay_in_panel",
        false,
        "Prefer a hidden tab in the current panel over leaving the panel.",
    ),
    boolean(
        "tabs.activate_after_closing_global",
        false,
        "Use all panels for previously active close selection.",
    ),
    boolean(
        "tabs.activate_after_closing_no_folded",
        true,
        "Skip folded descendants when finding the next active tab.",
    ),
    boolean(
        "tabs.activate_after_closing_no_discarded",
        true,
        "Prefer loaded tabs for close succession when any are available.",
    ),
    boolean(
        "tabs.activate_last_on_panel_switch_loaded_only",
        true,
        "Restore a loaded tab, without waking unloaded tabs, when switching panels.",
    ),
    boolean(
        "tabs.activate_last_on_panel_switch",
        true,
        "Restore the last active tab when switching panels.",
    ),
    boolean(
        "tabs.auto_scroll_to_new_tab",
        true,
        "Scroll to a new tab in the visible panel.",
    ),
    choice(
        "tabs.move_new_tab_pin",
        "start",
        ENDS,
        "Place tabs opened by a pinned tab at the start or end of the panel.",
    ),
    choice(
        "tabs.move_new_tab_parent",
        "last_child",
        OPENER,
        "Place a page-opened tab relative to its opener. None uses the general rule.",
    ),
    boolean(
        "tabs.move_new_tab_parent_indent",
        false,
        "Indent a page-opened tab under its opener when using default placement.",
    ),
    boolean(
        "tabs.move_new_tab_parent_active_panel",
        false,
        "Use the opener's placement only when it is in the selected panel.",
    ),
    choice(
        "tabs.move_new_tab_button",
        "end",
        NEW_TAB,
        "Place tabs from the sidebar new-tab button.",
    ),
    choice(
        "tabs.move_new_tab_button_active_pin",
        "start",
        ENDS,
        "Button placement for relative positions when the active tab is pinned.",
    ),
    choice(
        "tabs.move_new_tab",
        "end",
        NEW_TAB,
        "Place other new tabs, including Ctrl+T.",
    ),
    choice(
        "tabs.move_new_tab_active_pin",
        "start",
        ENDS,
        "General placement for relative positions when the active tab is pinned.",
    ),
];
