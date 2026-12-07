use super::{Browser, TabId};
use crate::browser::tab_group::group_title;
use crate::browser::tab_menu::GROUP_URL;
use crate::tabs::Drop;
use gpui_kit::{Context, SharedString, Window};

impl Browser {
    pub(super) fn group_from_shortcut(
        &mut self,
        ids: &[TabId],
        activate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let members = self.shortcut_group_members(ids);
        let Some(&first) = members.first() else {
            return;
        };
        let Some(position) = self.tree.shortcut_group_position(first) else {
            return;
        };
        let title = self.shortcut_group_title(&members);
        let Some(container) = self.tabs.get(&first).map(|tab| tab.container.clone()) else {
            return;
        };
        let Some(group) = self.open_menu_tab(position, container, window, cx) else {
            return;
        };
        self.move_shortcut_group_members(group, members, cx);
        self.load_tab_url(group, GROUP_URL, window, cx);
        self.update_tab(group, |tab| tab.custom_title = title);
        if activate {
            self.select_tab(group, window, cx);
        }
        self.selection.clear();
        self.finish_tab_move(group, window, cx);
    }

    fn shortcut_group_members(&self, ids: &[TabId]) -> Vec<TabId> {
        if self.tree.is_flat() {
            return self.tree.command_move_ids(ids);
        }
        self.tree
            .branch_roots(ids)
            .into_iter()
            .flat_map(|id| self.tree.branch(id))
            .collect()
    }

    fn move_shortcut_group_members(
        &mut self,
        group: TabId,
        mut members: Vec<TabId>,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.tree.panel(group) else {
            return;
        };
        if self.command_pins_are_local() {
            members.retain(|&id| !self.tree.is_pinned(id));
        }
        let moved = self.tree.move_command_items(
            &members,
            Drop {
                panel,
                parent: Some(group),
                before: None,
            },
        );
        self.refresh_idle_sleep_tabs(moved, cx);
    }

    fn shortcut_group_title(&self, members: &[TabId]) -> Option<SharedString> {
        let pages: Vec<_> = members
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .map(|tab| (tab.title.as_str(), tab.url.as_str()))
            .collect();
        (!pages.is_empty()).then(|| group_title(&pages).into())
    }
}
