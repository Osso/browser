//! Every key the user can change: Browser's own actions and the sidebar commands.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_widgets::shortcuts::{FixedKey, Shortcut, Shortcuts};

use super::tab_shortcuts::{CloseActiveTab, NavigateTab, UndoCloseTab};
use super::*;
use crate::prefs::Prefs;
use crate::tabs::TabNavigation::{Last, Next, Number, Previous};

/// A sidebar command, by its id in the table.
#[derive(Action, Clone, Debug, PartialEq)]
#[action(namespace = browser, no_json)]
pub(super) struct SidebarCommand(pub &'static str);

/// Which saved shortcuts are not in use, for the Shortcuts page.
#[derive(Default)]
pub(super) struct SavedShortcutsProblem(pub Option<SharedString>);

impl Global for SavedShortcutsProblem {}

macro_rules! table {
    ($($group:literal: [$($(#[$attr:meta])* (
        $id:literal, [$($key:literal),*], $label:literal, $action:expr
    )),* $(,)?]),* $(,)?) => {
        Vec::from([$($($(#[$attr])* Shortcut {
            id: $id,
            group: $group.into(),
            label: $label.into(),
            defaults: &[$($key),*],
            contexts: &[],
            action: || Box::new($action),
        }),*),*])
    };
}

fn table() -> Vec<Shortcut> {
    table! {
        "Browser": [
            ("new_window", ["ctrl-n"], "New window", NewWindow),
            ("new_private_window", ["ctrl-shift-p"], "New private window", NewPrivateWindow),
            ("focus_address", ["ctrl-l"], "Go to the address bar", FocusAddress),
            #[cfg(feature = "bookmarks")]
            ("bookmark_page", ["ctrl-d"], "Bookmark this page", BookmarkCurrent),
            ("_execute_sidebar_action", ["ctrl-e"], "Show or hide the sidebar", SidebarCommand("_execute_sidebar_action")),
            ("toggle_search", ["ctrl-shift-f"], "Search the sidebar", ToggleSearch),
            ("search", [], "Show the sidebar and search it", SidebarCommand("search")),
            #[cfg(feature = "bookmarks")]
            ("open_bookmarks_sub_panel", [], "Open the bookmarks sidebar", SidebarCommand("open_bookmarks_sub_panel")),
            ("quit", ["ctrl-shift-q"], "Quit Browser", QuitBrowser),
        ],
        "Page": [
            ("back", ["alt-left"], "Back", GoBack),
            ("forward", ["alt-right"], "Forward", GoForward),
            ("reload", ["f5", "ctrl-r"], "Reload", Reload),
            ("reload_bypass_cache", ["ctrl-shift-r", "ctrl-f5"], "Reload without the cache", ReloadBypassCache),
            ("find_in_page", ["ctrl-f"], "Find in the page", FindInPage),
            ("find_next", ["ctrl-g", "f3"], "Next match", FindNext),
            ("find_previous", ["ctrl-shift-g", "shift-f3"], "Previous match", FindPrevious),
            ("print_page", ["ctrl-p"], "Print", PrintPage),
            ("zoom_in", ["ctrl-+", "ctrl-="], "Zoom in", ZoomIn),
            ("zoom_out", ["ctrl--"], "Zoom out", ZoomOut),
        ],
        "Tabs": [
            ("new_tab", ["ctrl-t"], "New tab", NewTab),
            #[cfg(feature = "panels")]
            ("new_tab_on_panel", ["ctrl-space"], "New tab in the panel", SidebarCommand("new_tab_on_panel")),
            ("new_tab_in_group", ["ctrl-shift-space"], "New tab after this branch", SidebarCommand("new_tab_in_group")),
            ("new_tab_as_first_child", [], "New tab as first child", SidebarCommand("new_tab_as_first_child")),
            ("new_tab_as_last_child", [], "New tab as last child", SidebarCommand("new_tab_as_last_child")),
            ("close_tab", ["ctrl-w"], "Close the tab", CloseActiveTab),
            ("undo_close_tab", ["ctrl-shift-t"], "Reopen the closed tab", UndoCloseTab),
            ("duplicate_tabs", [], "Duplicate tabs", SidebarCommand("duplicate_tabs")),
            ("pin_tabs", [], "Pin or unpin tabs", SidebarCommand("pin_tabs")),
            ("edit_title", [], "Rename the tab", SidebarCommand("edit_title")),
            ("copy_title", [], "Copy titles", SidebarCommand("copy_title")),
            ("copy_url", [], "Copy addresses", SidebarCommand("copy_url")),
            ("copy_tmplt_0", [], "Copy with template 1", SidebarCommand("copy_tmplt_0")),
            ("copy_tmplt_1", [], "Copy with template 2", SidebarCommand("copy_tmplt_1")),
            ("copy_tmplt_2", [], "Copy with template 3", SidebarCommand("copy_tmplt_2")),
            ("copy_tmplt_3", [], "Copy with template 4", SidebarCommand("copy_tmplt_3")),
            ("copy_tmplt_4", [], "Copy with template 5", SidebarCommand("copy_tmplt_4")),
            ("unload_tabs", [], "Unload tabs", SidebarCommand("unload_tabs")),
            #[cfg(feature = "panels")]
            ("unload_all_tabs_in_panel", [], "Unload all tabs in the panel", SidebarCommand("unload_all_tabs_in_panel")),
            #[cfg(feature = "panels")]
            ("unload_other_tabs_in_panel", [], "Unload the other tabs in the panel", SidebarCommand("unload_other_tabs_in_panel")),
            #[cfg(feature = "panels")]
            ("unload_folded_tabs_in_panel", [], "Unload folded tabs in the panel", SidebarCommand("unload_folded_tabs_in_panel")),
            #[cfg(feature = "panels")]
            ("unload_all_tabs_in_inact_panels", [], "Unload all tabs in the other panels", SidebarCommand("unload_all_tabs_in_inact_panels")),
            #[cfg(feature = "panels")]
            ("rm_tab_on_panel", [], "Close the selected tabs in the panel", SidebarCommand("rm_tab_on_panel")),
            #[cfg(feature = "panels")]
            ("rm_tabs_above_in_panel", [], "Close tabs above in the panel", SidebarCommand("rm_tabs_above_in_panel")),
            #[cfg(feature = "panels")]
            ("rm_tabs_below_in_panel", [], "Close tabs below in the panel", SidebarCommand("rm_tabs_below_in_panel")),
            #[cfg(feature = "panels")]
            ("rm_tabs_other_in_panel", [], "Close the other tabs in the panel", SidebarCommand("rm_tabs_other_in_panel")),
        ],
        "Switch tabs": [
            ("next_visible_tab", ["ctrl-tab", "ctrl-pagedown"], "Next tab", NavigateTab(Next)),
            ("prev_visible_tab", ["ctrl-shift-tab", "ctrl-pageup"], "Previous tab", NavigateTab(Previous)),
            ("select_tab_1", ["ctrl-1"], "Tab 1", NavigateTab(Number(1))),
            ("select_tab_2", ["ctrl-2"], "Tab 2", NavigateTab(Number(2))),
            ("select_tab_3", ["ctrl-3"], "Tab 3", NavigateTab(Number(3))),
            ("select_tab_4", ["ctrl-4"], "Tab 4", NavigateTab(Number(4))),
            ("select_tab_5", ["ctrl-5"], "Tab 5", NavigateTab(Number(5))),
            ("select_tab_6", ["ctrl-6"], "Tab 6", NavigateTab(Number(6))),
            ("select_tab_7", ["ctrl-7"], "Tab 7", NavigateTab(Number(7))),
            ("select_tab_8", ["ctrl-8"], "Tab 8", NavigateTab(Number(8))),
            ("select_last_tab", ["ctrl-9"], "Last tab", NavigateTab(Last)),
            ("switch_to_next_tab", [], "Next tab in the sidebar order", SidebarCommand("switch_to_next_tab")),
            ("switch_to_prev_tab", [], "Previous tab in the sidebar order", SidebarCommand("switch_to_prev_tab")),
            ("switch_to_last_tab", [], "Last tab in the sidebar order", SidebarCommand("switch_to_last_tab")),
            ("switch_to_parent_tab", [], "Parent tab", SidebarCommand("switch_to_parent_tab")),
            ("activate_prev_active_tab", [], "Earlier tab in the history of use", SidebarCommand("activate_prev_active_tab")),
            ("activate_next_active_tab", [], "Later tab in the history of use", SidebarCommand("activate_next_active_tab")),
            #[cfg(feature = "panels")]
            ("activate_panel_prev_active_tab", [], "Earlier tab in the panel's history of use", SidebarCommand("activate_panel_prev_active_tab")),
            #[cfg(feature = "panels")]
            ("activate_panel_next_active_tab", [], "Later tab in the panel's history of use", SidebarCommand("activate_panel_next_active_tab")),
            ("activate_prev_active_tab_c", [], "Switch between the last two tabs", SidebarCommand("activate_prev_active_tab_c")),
            ("switch_to_tab_0", [], "Tab 1, pinned tabs included", SidebarCommand("switch_to_tab_0")),
            ("switch_to_tab_1", [], "Tab 2, pinned tabs included", SidebarCommand("switch_to_tab_1")),
            ("switch_to_tab_2", [], "Tab 3, pinned tabs included", SidebarCommand("switch_to_tab_2")),
            ("switch_to_tab_3", [], "Tab 4, pinned tabs included", SidebarCommand("switch_to_tab_3")),
            ("switch_to_tab_4", [], "Tab 5, pinned tabs included", SidebarCommand("switch_to_tab_4")),
            ("switch_to_tab_5", [], "Tab 6, pinned tabs included", SidebarCommand("switch_to_tab_5")),
            ("switch_to_tab_6", [], "Tab 7, pinned tabs included", SidebarCommand("switch_to_tab_6")),
            ("switch_to_tab_7", [], "Tab 8, pinned tabs included", SidebarCommand("switch_to_tab_7")),
            ("switch_to_tab_8", [], "Tab 9, pinned tabs included", SidebarCommand("switch_to_tab_8")),
            ("switch_to_tab_9", [], "Tab 10, pinned tabs included", SidebarCommand("switch_to_tab_9")),
            ("switch_to_unpinned_tab_0", [], "Unpinned tab 1", SidebarCommand("switch_to_unpinned_tab_0")),
            ("switch_to_unpinned_tab_1", [], "Unpinned tab 2", SidebarCommand("switch_to_unpinned_tab_1")),
            ("switch_to_unpinned_tab_2", [], "Unpinned tab 3", SidebarCommand("switch_to_unpinned_tab_2")),
            ("switch_to_unpinned_tab_3", [], "Unpinned tab 4", SidebarCommand("switch_to_unpinned_tab_3")),
            ("switch_to_unpinned_tab_4", [], "Unpinned tab 5", SidebarCommand("switch_to_unpinned_tab_4")),
            ("switch_to_unpinned_tab_5", [], "Unpinned tab 6", SidebarCommand("switch_to_unpinned_tab_5")),
            ("switch_to_unpinned_tab_6", [], "Unpinned tab 7", SidebarCommand("switch_to_unpinned_tab_6")),
            ("switch_to_unpinned_tab_7", [], "Unpinned tab 8", SidebarCommand("switch_to_unpinned_tab_7")),
            ("switch_to_unpinned_tab_8", [], "Unpinned tab 9", SidebarCommand("switch_to_unpinned_tab_8")),
            ("switch_to_unpinned_tab_9", [], "Unpinned tab 10", SidebarCommand("switch_to_unpinned_tab_9")),
        ],
        "Tab tree": [
            ("fold_branch", [], "Fold the branch", SidebarCommand("fold_branch")),
            ("expand_branch", [], "Unfold the branch", SidebarCommand("expand_branch")),
            ("toggle_branch", [], "Fold or unfold the branch", SidebarCommand("toggle_branch")),
            ("fold_inact_branches", [], "Fold the inactive branches", SidebarCommand("fold_inact_branches")),
            ("move_tabs_up", [], "Move tabs up", SidebarCommand("move_tabs_up")),
            ("move_tabs_down", [], "Move tabs down", SidebarCommand("move_tabs_down")),
            ("tabs_indent", [], "Indent tabs", SidebarCommand("tabs_indent")),
            ("tabs_outdent", [], "Outdent tabs", SidebarCommand("tabs_outdent")),
            ("move_tab_to_active", [], "Move tabs to the active tab", SidebarCommand("move_tab_to_active")),
            ("group_tabs", [], "Group tabs", SidebarCommand("group_tabs")),
            ("group_tabs_act", [], "Group tabs under the active tab", SidebarCommand("group_tabs_act")),
            ("flatten_tabs", [], "Flatten tabs", SidebarCommand("flatten_tabs")),
            ("sort_tabs_by_title_asc", [], "Sort tabs by title, ascending", SidebarCommand("sort_tabs_by_title_asc")),
            ("sort_tabs_by_title_des", [], "Sort tabs by title, descending", SidebarCommand("sort_tabs_by_title_des")),
            ("sort_tabs_by_url_asc", [], "Sort tabs by address, ascending", SidebarCommand("sort_tabs_by_url_asc")),
            ("sort_tabs_by_url_des", [], "Sort tabs by address, descending", SidebarCommand("sort_tabs_by_url_des")),
            ("sort_tabs_by_time_asc", [], "Sort tabs by time, ascending", SidebarCommand("sort_tabs_by_time_asc")),
            ("sort_tabs_by_time_des", [], "Sort tabs by time, descending", SidebarCommand("sort_tabs_by_time_des")),
        ],
        "Panels": [
            #[cfg(feature = "panels")]
            ("next_panel", ["alt-."], "Next panel", SidebarCommand("next_panel")),
            #[cfg(feature = "panels")]
            ("prev_panel", ["alt-,"], "Previous panel", SidebarCommand("prev_panel")),
            #[cfg(feature = "panels")]
            ("loop_panels_forwards", [], "Next panel, then around", SidebarCommand("loop_panels_forwards")),
            #[cfg(feature = "panels")]
            ("loop_panels_backwards", [], "Previous panel, then around", SidebarCommand("loop_panels_backwards")),
            #[cfg(feature = "panels")]
            ("switch_to_prev_panel", [], "Panel used before", SidebarCommand("switch_to_prev_panel")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_0", [], "Panel 1", SidebarCommand("switch_to_panel_0")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_1", [], "Panel 2", SidebarCommand("switch_to_panel_1")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_2", [], "Panel 3", SidebarCommand("switch_to_panel_2")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_3", [], "Panel 4", SidebarCommand("switch_to_panel_3")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_4", [], "Panel 5", SidebarCommand("switch_to_panel_4")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_5", [], "Panel 6", SidebarCommand("switch_to_panel_5")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_6", [], "Panel 7", SidebarCommand("switch_to_panel_6")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_7", [], "Panel 8", SidebarCommand("switch_to_panel_7")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_8", [], "Panel 9", SidebarCommand("switch_to_panel_8")),
            #[cfg(feature = "panels")]
            ("switch_to_panel_9", [], "Panel 10", SidebarCommand("switch_to_panel_9")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_0", [], "Move tabs to panel 1", SidebarCommand("move_tabs_to_panel_0")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_1", [], "Move tabs to panel 2", SidebarCommand("move_tabs_to_panel_1")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_2", [], "Move tabs to panel 3", SidebarCommand("move_tabs_to_panel_2")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_3", [], "Move tabs to panel 4", SidebarCommand("move_tabs_to_panel_3")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_4", [], "Move tabs to panel 5", SidebarCommand("move_tabs_to_panel_4")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_5", [], "Move tabs to panel 6", SidebarCommand("move_tabs_to_panel_5")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_6", [], "Move tabs to panel 7", SidebarCommand("move_tabs_to_panel_6")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_7", [], "Move tabs to panel 8", SidebarCommand("move_tabs_to_panel_7")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_8", [], "Move tabs to panel 9", SidebarCommand("move_tabs_to_panel_8")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_9", [], "Move tabs to panel 10", SidebarCommand("move_tabs_to_panel_9")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_start", [], "Move tabs to the start of the panel", SidebarCommand("move_tabs_to_panel_start")),
            #[cfg(feature = "panels")]
            ("move_tabs_to_panel_end", [], "Move tabs to the end of the panel", SidebarCommand("move_tabs_to_panel_end")),
            #[cfg(feature = "panels")]
            ("scroll_to_active_panel_top", [], "Scroll to the top of the panel", SidebarCommand("scroll_to_active_panel_top")),
            #[cfg(feature = "panels")]
            ("scroll_to_active_panel_bottom", [], "Scroll to the bottom of the panel", SidebarCommand("scroll_to_active_panel_bottom")),
            #[cfg(feature = "panels")]
            ("hide_act_panel", [], "Hide the panel", SidebarCommand("hide_act_panel")),
            #[cfg(feature = "panels")]
            ("open_panel_config", [], "Open the panel settings", SidebarCommand("open_panel_config")),
            #[cfg(feature = "panels")]
            ("sort_panel_tabs_by_title_asc", [], "Sort the panel's tabs by title, ascending", SidebarCommand("sort_panel_tabs_by_title_asc")),
            #[cfg(feature = "panels")]
            ("sort_panel_tabs_by_title_des", [], "Sort the panel's tabs by title, descending", SidebarCommand("sort_panel_tabs_by_title_des")),
            #[cfg(feature = "panels")]
            ("sort_panel_tabs_by_url_asc", [], "Sort the panel's tabs by address, ascending", SidebarCommand("sort_panel_tabs_by_url_asc")),
            #[cfg(feature = "panels")]
            ("sort_panel_tabs_by_url_des", [], "Sort the panel's tabs by address, descending", SidebarCommand("sort_panel_tabs_by_url_des")),
            #[cfg(feature = "panels")]
            ("sort_panel_tabs_by_time_asc", [], "Sort the panel's tabs by time, ascending", SidebarCommand("sort_panel_tabs_by_time_asc")),
            #[cfg(feature = "panels")]
            ("sort_panel_tabs_by_time_des", [], "Sort the panel's tabs by time, descending", SidebarCommand("sort_panel_tabs_by_time_des")),
        ],
        "Sidebar selection": [
            ("up", ["alt-up"], "Select up", SidebarCommand("up")),
            ("down", ["alt-down"], "Select down", SidebarCommand("down")),
            ("up_shift", ["alt-shift-up"], "Extend the selection up", SidebarCommand("up_shift")),
            ("down_shift", ["alt-shift-down"], "Extend the selection down", SidebarCommand("down_shift")),
            ("activate", ["alt-space"], "Open the selection", SidebarCommand("activate")),
            ("reset_selection", ["alt-r"], "Clear the selection", SidebarCommand("reset_selection")),
            ("select_all", [], "Select all", SidebarCommand("select_all")),
            ("sel_tabs_branch", [], "Select the branch", SidebarCommand("sel_tabs_branch")),
            ("sel_child_tabs", [], "Select the child tabs", SidebarCommand("sel_child_tabs")),
            #[cfg(feature = "panels")]
            ("sel_next_panel", [], "Select the next panel", SidebarCommand("sel_next_panel")),
            #[cfg(feature = "panels")]
            ("sel_prev_panel", [], "Select the previous panel", SidebarCommand("sel_prev_panel")),
            ("lock_selection", [], "Keep the selection", SidebarCommand("lock_selection")),
            ("menu", [], "Open the menu of the selection", SidebarCommand("menu")),
        ],
    }
}

/// Binds the table's keys with the user's changes, which are saved with the other preferences.
pub(super) fn install(prefs: Rc<RefCell<Prefs>>, cx: &mut App) {
    let saved = prefs.borrow().shortcuts().clone();
    let result = Shortcuts::new(table())
        .fixed(vec![FixedKey {
            keys: &["escape"],
            group: "Browser".into(),
            label: "Close what is open".into(),
        }])
        .refuse(refuse)
        .install_with(
            saved,
            move |changes, cx| {
                prefs
                    .borrow_mut()
                    .save_shortcuts(changes.clone())
                    .map_err(anyhow::Error::msg)?;
                cx.set_global(SavedShortcutsProblem::default());
                Ok(())
            },
            cx,
        );
    report(result, cx);
}

/// Puts the saved shortcuts in effect after a backup changed them.
pub(super) fn reload(prefs: &RefCell<Prefs>, cx: &mut App) {
    let saved = prefs.borrow().shortcuts().clone();
    let result = gpui_widgets::shortcuts::replace(saved, cx);
    report(result, cx);
}

fn report(result: anyhow::Result<()>, cx: &mut App) {
    let problem = result.err().map(|error| {
        log::warn!("{error:#}");
        format!("{error:#}").into()
    });
    cx.set_global(SavedShortcutsProblem(problem));
}

/// Why `key` must stay with web pages, or nothing.
fn refuse(key: &str) -> Option<SharedString> {
    const EDITING: [&str; 6] = [
        "ctrl-a",
        "ctrl-c",
        "ctrl-v",
        "ctrl-x",
        "ctrl-z",
        "ctrl-shift-z",
    ];
    let stroke = Keystroke::parse_with_os(key, OperatingSystem::Linux).ok()?;
    let mods = stroke.modifiers;
    let types = !(mods.control || mods.alt || mods.platform || mods.function)
        && !is_function_key(&stroke.key);
    (types || EDITING.contains(&key))
        .then(|| "Web pages need this key for typing and editing.".into())
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f')
        .is_some_and(|number| number.parse::<u8>().is_ok())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{refuse, table};

    #[test]
    fn ids_and_default_keys_are_unique_and_no_default_is_refused() {
        let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
        for shortcut in table() {
            assert!(ids.insert(shortcut.id), "{}", shortcut.id);
            for key in shortcut.defaults {
                assert!(keys.insert(*key), "{key}");
                assert_eq!(refuse(key), None, "{key}");
            }
        }
    }

    #[test]
    fn keys_that_type_or_edit_in_web_pages_are_refused() {
        for key in ["k", "shift-k", "space", "enter", "tab", "shift-tab", "left"] {
            assert!(refuse(key).is_some(), "{key}");
        }
        for key in [
            "ctrl-a",
            "ctrl-c",
            "ctrl-v",
            "ctrl-x",
            "ctrl-z",
            "ctrl-shift-z",
        ] {
            assert!(refuse(key).is_some(), "{key}");
        }
        for key in [
            "f6",
            "shift-f5",
            "alt-k",
            "ctrl-shift-k",
            "ctrl-n",
            "super-k",
        ] {
            assert_eq!(refuse(key), None, "{key}");
        }
    }
}
