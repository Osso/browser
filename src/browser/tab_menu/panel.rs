use std::borrow::Cow;
use std::collections::HashSet;

use gpui_kit::{Context, Window};

use super::{Action, Menu, Row, Tool, sort_submenu};
use crate::browser::{Browser, style};
use crate::engine::TabId;
use crate::tabs::PanelId;

impl Browser {
    pub(super) fn panel_menu_entries(&self, panel: PanelId) -> Menu {
        let regular = self.tree.panel_tab_ids(panel, false);
        let all = self.tree.panel_tab_ids(panel, true);
        let tools = self.panel_menu_tools(&regular, &all);
        let has_tabs = !regular.is_empty();
        let rows = vec![
            sort_submenu("Sort all", regular.len() > 1, true),
            Row::Separator,
            Row::conditional("Select all tabs", has_tabs, Action::SelectAll(panel)),
            Row::conditional(
                "Collapse inactive branches",
                regular.len() >= 3,
                Action::Collapse(panel),
            ),
            Row::conditional(
                "Close duplicates",
                !self.find_panel_duplicates(&regular).is_empty(),
                Action::CloseDuplicates,
            ),
            Row::conditional("Close tabs", has_tabs && self.tabs.len() > 1, Action::Close),
            Row::Separator,
            Row::conditional(
                "Save panel in bookmarks",
                !all.is_empty(),
                Action::SavePanelBookmarks(panel, false),
            ),
            Row::action(
                "Restore from bookmarks",
                Action::RestorePanelBookmarks(panel),
            ),
            Row::conditional(
                "Convert to bookmarks",
                self.panel_ids().len() > 1,
                Action::SavePanelBookmarks(panel, true),
            ),
            Row::Separator,
            Row::conditional(
                "Hide panel",
                self.nearest_unhidden_panel(panel).is_some(),
                Action::HidePanel(panel),
            ),
            Row::Separator,
            Row::action("Panel settings", Action::EditPanel(panel)),
            Row::action("Link bookmark folder", Action::LinkPanelBookmarks(panel)),
            Row::conditional(
                "Unlink bookmarks",
                self.panel(panel).linked_bookmark_folder.is_some(),
                Action::UnlinkPanelBookmarks(panel),
            ),
            Row::action("New panel", Action::NewPanel),
            Row::conditional(
                "Remove panel",
                self.panel_ids().len() > 1,
                Action::RemovePanel(panel),
            ),
        ];
        Menu { tools, rows }
    }

    fn panel_menu_tools(&self, regular: &[TabId], all: &[TabId]) -> Vec<Tool> {
        let audible = all.iter().any(|id| self.is_audible(*id));
        vec![
            Tool::undo(!self.closed_tabs.is_empty()),
            Tool {
                label: "Mute all audible",
                icon: Cow::Borrowed(style::icon::MUTE),
                action: audible.then_some(Action::Mute(true)),
            },
            Tool {
                label: "Reload tabs",
                icon: Cow::Borrowed(style::icon::RELOAD),
                action: (!regular.is_empty()).then_some(Action::Reload),
            },
            Tool {
                label: "Unload tabs",
                icon: Cow::Borrowed(style::icon::UNLOAD),
                action: self.can_unload(all).then_some(Action::Unload),
            },
        ]
    }

    pub(super) fn run_panel_action(
        &mut self,
        panel: PanelId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let include_pinned = matches!(action, Action::Mute(_) | Action::Unload);
        let mut ids = self.tree.panel_tab_ids(panel, include_pinned);
        if matches!(action, Action::Mute(_)) {
            ids.retain(|id| self.is_audible(*id));
        }
        if matches!(action, Action::Close) {
            self.close_tabs_without_children(&ids, window, cx);
            return;
        }
        self.apply_tab_action(action, &ids, window, cx);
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

    fn find_panel_duplicates(&self, ids: &[TabId]) -> Vec<TabId> {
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
        let ordered = self.panel_ids();
        let from = ordered.iter().position(|&id| id == panel)?;
        ordered
            .into_iter()
            .enumerate()
            .filter(|(_, other)| *other != panel && !self.manually_hidden_panels.contains(other))
            .min_by_key(|(index, other)| (self.tree.count(*other) == 0, index.abs_diff(from)))
            .map(|(_, id)| id)
    }
}
