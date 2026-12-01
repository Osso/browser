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
            (
                "save_bookmarks",
                Row::conditional(
                    "Save panel in bookmarks",
                    !all.is_empty(),
                    Action::SavePanelBookmarks(panel, false),
                ),
            ),
            (
                "restore_bookmarks",
                Row::action(
                    "Restore from bookmarks",
                    Action::RestorePanelBookmarks(panel),
                ),
            ),
            (
                "convert_bookmarks",
                Row::action(
                    "Convert to bookmarks",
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
            (
                "link_bookmarks",
                Row::action("Link bookmark folder", Action::LinkPanelBookmarks(panel)),
            ),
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
                Row::conditional(
                    "Remove panel",
                    self.panel_ids().len() > 1,
                    Action::RemovePanel(panel),
                ),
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
