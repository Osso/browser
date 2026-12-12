use super::{Browser, Destination, TabId};
use crate::settings::TabSettings;
use gpui_kit::{Context, Window};

impl Browser {
    pub(super) fn change_branch_folds(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.sidebar_destination() {
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks if !self.selected_bookmark_ids().is_empty() => {
                return self.change_bookmark_branch_folds(command, cx);
            }
            Destination::History if self.selection_count(cx) != 0 => return,
            _ => {}
        }
        if self.tree.is_flat() {
            return;
        }
        let has_selection = !self.selected_tabs().is_empty();
        for tab in self.command_targets() {
            self.change_tab_fold(tab, command, has_selection, window, cx);
        }
    }

    fn change_tab_fold(
        &mut self,
        tab: TabId,
        command: &str,
        has_selection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folded = self.tree.is_folded(tab);
        match command {
            "fold_branch" if !folded => self.fold_command_tab(tab, window, cx),
            "expand_branch" if folded || !has_selection => self.expand_command_tab(tab, window, cx),
            "toggle_branch" if folded => self.expand_command_tab(tab, window, cx),
            "toggle_branch" => self.fold_command_tab(tab, window, cx),
            _ => {}
        }
    }

    fn fold_command_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tree.is_parent(tab) {
            return;
        }
        let previous = self.folded_before_policy_change();
        self.tree.fold(tab);
        self.finish_command_fold(previous, window, cx);
    }

    fn expand_command_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.folded_before_policy_change();
        let expansion = TabSettings(&self.prefs.borrow()).expansion();
        self.tree.expand_command_branch(tab, expansion);
        self.finish_command_fold(previous, window, cx);
    }

    fn finish_command_fold(
        &mut self,
        previous: Option<std::collections::HashSet<TabId>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let covering_parent = self
            .tree
            .ancestors(self.active)
            .filter(|&id| self.tree.is_folded(id))
            .last();
        if let Some(parent) = covering_parent {
            self.select_tab(parent, window, cx);
        }
        self.schedule_changed_folds(previous, cx);
        self.session_changed(cx);
        cx.notify();
    }
}
