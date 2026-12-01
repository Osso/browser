use std::collections::HashSet;

use gpui_kit::{Context, Window};

use super::{Action, Menu, Row, Tool, sort_submenu};
use crate::browser::{Browser, PANELS, style};
use crate::engine::TabId;
use crate::tabs::PanelId;

impl Browser {
    pub(super) fn panel_menu_entries(&self, panel: PanelId) -> Menu {
        let regular = self.tree.panel_tab_ids(panel, false);
        let all = self.tree.panel_tab_ids(panel, true);
        let tools = self.panel_menu_tools(&regular, &all);
        let has_tabs = !regular.is_empty();
        let rows = vec![
            sort_submenu("Sort all", regular.len() > 1),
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
                "Hide panel",
                self.nearest_unhidden_panel(panel).is_some(),
                Action::HidePanel(panel),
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
                icon: style::icon::MUTE,
                action: audible.then_some(Action::Mute(true)),
            },
            Tool {
                label: "Reload tabs",
                icon: style::icon::RELOAD,
                action: (!regular.is_empty()).then_some(Action::Reload),
            },
            Tool {
                label: "Unload tabs",
                icon: style::icon::UNLOAD,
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
            self.close_panel_tabs(&ids, window, cx);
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

    pub(super) fn close_panel_duplicates(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let duplicates = self.find_panel_duplicates(ids);
        self.close_panel_tabs(&duplicates, window, cx);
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

    fn close_panel_tabs(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        for &id in ids.iter().rev() {
            self.close_tab_with_policy(id, false, window, cx);
        }
        self.selection.clear();
    }

    pub(super) fn hide_nav_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(next) = self.nearest_unhidden_panel(panel) else {
            return;
        };
        self.manually_hidden_panels[panel] = true;
        if self.active_panel == panel {
            self.select_panel(next, window, cx);
        }
    }

    fn nearest_unhidden_panel(&self, panel: PanelId) -> Option<PanelId> {
        (0..PANELS.len())
            .filter(|&other| other != panel && !self.manually_hidden_panels[other])
            .min_by_key(|&other| (self.tree.count(other) == 0, other.abs_diff(panel)))
    }
}
