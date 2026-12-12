use std::borrow::Cow;
use std::collections::HashSet;

use gpui_kit::{Context, Window};

use super::{Action, Menu, NamedTool, Row, Tool, sort_submenu};
use crate::browser::{Browser, style};
use crate::engine::TabId;
use crate::prefs::menu::PANEL_LAYOUT;
use crate::tabs::PanelId;

impl Browser {
    pub(super) fn panel_menu_entries(&self, panel: PanelId) -> Menu {
        let regular = self.tree.panel_tab_ids(panel, false);
        let all = self.tree.panel_tab_ids(panel, true);
        let tools = self.panel_menu_tools(&regular, &all);
        let has_tabs = !regular.is_empty();
        let removable = self.prefs.borrow().panel_layout().can_remove(panel);
        #[cfg(feature = "bookmarks")]
        let agent = self.panel(panel).agent;
        #[cfg(not(feature = "bookmarks"))]
        let _agent = self.panel(panel).agent;
        let rows = vec![
            ("sort", sort_submenu("Sort all", regular.len() > 1, true)),
            (
                "select_all",
                Row::conditional("Select all tabs", has_tabs, Action::SelectAll(panel)),
            ),
            (
                "collapse",
                Row::conditional(
                    "Collapse inactive branches",
                    regular.len() >= 3,
                    Action::Collapse(panel),
                ),
            ),
            (
                "dedupe",
                Row::conditional(
                    "Close duplicates",
                    !self.find_panel_duplicates(&regular).is_empty(),
                    Action::CloseDuplicates,
                ),
            ),
            (
                "close",
                Row::conditional("Close tabs", has_tabs && self.tabs.len() > 1, Action::Close),
            ),
            #[cfg(feature = "bookmarks")]
            (
                "save_bookmarks",
                Row::conditional(
                    "Save panel in bookmarks",
                    !all.is_empty(),
                    Action::SavePanelBookmarks(panel, false),
                ),
            ),
            #[cfg(feature = "bookmarks")]
            (
                "restore_bookmarks",
                Row::action(
                    "Restore from bookmarks",
                    Action::RestorePanelBookmarks(panel),
                ),
            ),
            #[cfg(feature = "bookmarks")]
            (
                "convert_bookmarks",
                Row::conditional(
                    "Convert to bookmarks",
                    !agent,
                    Action::SavePanelBookmarks(panel, true),
                ),
            ),
            (
                "hide",
                Row::conditional(
                    "Hide panel",
                    self.nearest_unhidden_panel(panel).is_some(),
                    Action::HidePanel(panel),
                ),
            ),
            (
                "settings",
                Row::action("Panel settings", Action::EditPanel(panel)),
            ),
            (
                "sidebar_settings",
                Row::action("Settings in sidebar", Action::EditPanelInSidebar(panel)),
            ),
            #[cfg(feature = "bookmarks")]
            (
                "link_bookmarks",
                Row::action("Link bookmark folder", Action::LinkPanelBookmarks(panel)),
            ),
            #[cfg(feature = "bookmarks")]
            (
                "unlink_bookmarks",
                Row::conditional(
                    "Unlink bookmarks",
                    self.panel(panel).linked_bookmark_folder.is_some(),
                    Action::UnlinkPanelBookmarks(panel),
                ),
            ),
            ("new_panel", Row::action("New panel", Action::NewPanel)),
            (
                "remove_panel",
                Row::conditional("Remove panel", removable, Action::RemovePanel(panel)),
            ),
            (
                "paste",
                Row::action("Paste tabs", Action::Paste(Some(panel))),
            ),
        ];
        self.build_tab_context_menu(PANEL_LAYOUT, tools, rows)
    }

    fn panel_menu_tools(&self, regular: &[TabId], all: &[TabId]) -> Vec<NamedTool> {
        let audible = all.iter().any(|id| self.is_audible(*id));
        vec![
            ("undo", Tool::undo(!self.closed_tabs.is_empty())),
            (
                "mute",
                Tool {
                    label: "Mute all audible",
                    icon: Cow::Borrowed(style::icon::MUTE),
                    action: audible.then_some(Action::Mute(true)),
                },
            ),
            (
                "reload",
                Tool {
                    label: "Reload tabs",
                    icon: Cow::Borrowed(style::icon::RELOAD),
                    action: (!regular.is_empty()).then_some(Action::Reload),
                },
            ),
            (
                "unload",
                Tool {
                    label: "Unload tabs",
                    icon: Cow::Borrowed(style::icon::UNLOAD),
                    action: self.can_unload_in_bulk(all).then_some(Action::UnloadBulk),
                },
            ),
        ]
    }

    pub(super) fn run_panel_action(
        &mut self,
        panel: PanelId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let include_pinned = matches!(action, Action::Mute(_) | Action::UnloadBulk);
        let mut ids = self.tree.panel_tab_ids(panel, include_pinned);
        if matches!(action, Action::Mute(_)) {
            ids.retain(|id| self.is_audible(*id));
        }
        match action {
            Action::Close => self.close_tabs_without_children(&ids, window, cx),
            _ => self.apply_tab_action(action, &ids, window, cx),
        }
    }

    fn is_audible(&self, id: TabId) -> bool {
        self.tabs
            .get(&id)
            .is_some_and(|tab| tab.playing && !tab.muted)
    }

    pub(super) fn select_all_panel_tabs(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_panel(panel, window, cx);
        self.selection.select_panel(&self.tree, panel);
    }

    pub(in crate::browser) fn close_panel_duplicates(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let duplicates = self.find_panel_duplicates(ids);
        self.close_tabs_without_children(&duplicates, window, cx);
    }

    pub(super) fn find_panel_duplicates(&self, ids: &[TabId]) -> Vec<TabId> {
        let mut seen = HashSet::new();
        ids.iter()
            .copied()
            .filter(|id| {
                self.tabs
                    .get(id)
                    .is_some_and(|tab| !seen.insert(tab.url.as_str()))
            })
            .collect()
    }

    pub(in crate::browser) fn hide_nav_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(next) = self.nearest_unhidden_panel(panel) else {
            return;
        };
        self.manually_hidden_panels.insert(panel);
        if self.active_panel == panel {
            self.select_panel(next, window, cx);
        }
        self.session_changed(cx);
    }

    fn nearest_unhidden_panel(&self, panel: PanelId) -> Option<PanelId> {
        nearest_shown_panel(
            &self.panel_ids(),
            panel,
            &self.manually_hidden_panels,
            |id| self.tree.count(id) == 0,
        )
    }
}

/// The panel to show after hiding `panel`: the closest panel in order that is
/// not hidden, preferring panels with tabs. Ties go to the earlier panel.
fn nearest_shown_panel(
    ordered: &[PanelId],
    panel: PanelId,
    hidden: &HashSet<PanelId>,
    is_empty: impl Fn(PanelId) -> bool,
) -> Option<PanelId> {
    let from = ordered.iter().position(|&id| id == panel)?;
    ordered
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, other)| *other != panel && !hidden.contains(other))
        .min_by_key(|&(index, other)| (is_empty(other), index.abs_diff(from)))
        .map(|(_, id)| id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::nearest_shown_panel;

    #[test]
    fn hiding_a_panel_moves_to_the_closest_shown_panel_with_tabs() {
        let ordered = [1, 2, 3, 4, 5];
        let nearest = |panel, hidden: &[usize], empty: &[usize]| {
            let hidden = hidden.iter().copied().collect::<HashSet<_>>();
            nearest_shown_panel(&ordered, panel, &hidden, |id| empty.contains(&id))
        };
        assert_eq!(nearest(3, &[], &[]), Some(2));
        assert_eq!(nearest(3, &[2], &[]), Some(4));
        assert_eq!(nearest(3, &[], &[2, 4]), Some(1));
        assert_eq!(nearest(3, &[], &[1, 2, 4, 5]), Some(2));
        assert_eq!(nearest(1, &[2, 3, 4, 5], &[]), None);
        assert_eq!(nearest(9, &[], &[]), None);
    }
}
