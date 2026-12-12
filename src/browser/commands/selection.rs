use super::super::style::{self, scaled_px};
use super::*;

impl Browser {
    pub(super) fn visible_tab_ids(&self, include_pinned: bool) -> Vec<TabId> {
        let Destination::Tabs(panel) = self.sidebar_destination() else {
            return Vec::new();
        };
        let mut ids = self.pinned_scope(panel, include_pinned);
        let visible = if self.sidebar_search.needle().is_some() {
            self.search_tab_ids()
        } else {
            self.tree.ordered_unpinned(Some(panel), true)
        };
        ids.extend(visible);
        ids
    }

    fn pinned_scope(&self, panel: PanelId, include_pinned: bool) -> Vec<TabId> {
        if include_pinned {
            self.pinned_ids_in_sidebar(panel)
        } else {
            Vec::new()
        }
    }

    pub(super) fn numbered_tab_ids(&self, include_local_pins: bool) -> Vec<TabId> {
        let Destination::Tabs(panel) = self.sidebar_destination() else {
            return Vec::new();
        };
        let panel_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
        numbered_tabs(&self.tree, panel, include_local_pins && panel_pins)
    }

    fn all_panel_selection_ids(&self) -> Vec<TabId> {
        if self.sidebar_search.needle().is_some() {
            return self.visible_tab_ids(true);
        }
        let Destination::Tabs(panel) = self.sidebar_destination() else {
            return Vec::new();
        };
        let mut ids = self.pinned_ids_in_sidebar(panel);
        ids.extend(self.numbered_tab_ids(false));
        ids
    }

    pub(in crate::browser) fn selected_tabs(&self) -> Vec<TabId> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        let mut ids = self.all_panel_selection_ids();
        ids.retain(|&id| self.selection.contains(id));
        ids
    }

    pub(in crate::browser) fn command_targets(&self) -> Vec<TabId> {
        let selected = self.selected_tabs();
        if !selected.is_empty() {
            return selected;
        }
        vec![self.active]
    }

    pub(in crate::browser) fn shown_tab_targets(&self) -> Vec<TabId> {
        let mut targets = self.selected_tabs();
        if targets.is_empty() && self.visible_tab_ids(true).contains(&self.active) {
            targets.push(self.active);
        }
        targets
    }

    pub(super) fn edit_command_titles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.command_targets();
        let Some(&tab) = targets.first() else { return };
        if !self.visible_tab_ids(true).contains(&tab) {
            let Some(panel) = self.tree.panel(tab) else {
                return;
            };
            self.clear_sidebar_search(window, cx);
            self.show_activated_tab_panel(panel);
            self.tree.reveal(tab);
            self.scroll_to_tab(tab, cx);
        }
        self.commands.sidebar_open = true;
        self.selection.clear();
        self.apply_tab_action(Action::EditTitle, &[tab], window, cx);
        cx.notify();
    }

    pub(in crate::browser) fn tab_selection_scope(&self, tab: TabId) -> Vec<TabId> {
        let pinned = self.tree.is_pinned(tab);
        let mut ids = self.visible_tab_ids(pinned);
        ids.retain(|&id| self.tree.is_pinned(id) == pinned);
        ids
    }

    pub(in crate::browser) fn select_all_sidebar_rows(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "bookmarks")]
        if self.sidebar_destination() == Destination::Bookmarks {
            self.select_all_bookmark_rows(false, cx);
            return;
        }
        let tabs = if self.sidebar_search.needle().is_some() {
            self.search_tab_ids()
        } else {
            self.numbered_tab_ids(true)
        };
        self.commands.selection_anchor = tabs.first().copied();
        self.selection.select_ids(tabs);
        self.clear_search_cursor();
        self.clear_panel_selection();
        cx.notify();
    }

    pub(super) fn toggle_sidebar_selection_lock(&mut self, cx: &mut Context<Self>) {
        if self.selected_destination().is_some() {
            return;
        }
        match self.sidebar_destination() {
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks => self.toggle_bookmark_selection_lock(cx),
            Destination::Tabs(panel) => self.toggle_tab_selection_lock(panel, cx),
            Destination::History => {}
        }
    }

    fn toggle_tab_selection_lock(&mut self, panel: PanelId, cx: &mut Context<Self>) {
        if self.selection.is_empty() && self.tree.panel(self.active) == Some(panel) {
            self.selection.select_ids(vec![self.active]);
        }
        if !self.selection.is_empty() {
            self.commands.selection_locked = !self.commands.selection_locked;
            cx.notify();
        }
    }

    pub(super) fn step_selection(
        &mut self,
        direction: Direction,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        if !extend && self.step_shortcut_popup(direction, cx) {
            return;
        }
        #[cfg(feature = "bookmarks")]
        if self.sidebar_destination() == Destination::Bookmarks {
            self.step_bookmark_selection(direction, extend, cx);
            return;
        }
        if self.sidebar_is_previewing_or_filtering() {
            self.step_search_result(direction, extend, cx);
            return;
        }
        if self.sidebar_destination() == Destination::History {
            self.step_history_result(direction, extend, cx);
            return;
        }
        let ids = self.visible_tab_ids(true);
        let prefs = self.prefs.borrow();
        let first_active = prefs.bool("keybindings.selectActiveTabFirst");
        let cyclic = prefs.bool("keybindings.selectCyclic");
        drop(prefs);
        let cursor = self
            .commands
            .selection_cursor
            .filter(|&tab| self.selection.contains(tab));
        let target = next_selection(&ids, cursor, self.active, direction, first_active, cyclic);
        let Some(id) = target else { return };
        if extend {
            let scope = self.tab_selection_scope(id);
            let anchor = self
                .commands
                .selection_anchor
                .or(cursor)
                .unwrap_or(self.active);
            self.select_tab_range(&scope, anchor, id);
        } else {
            self.selection.select_ids(vec![id]);
            self.commands.selection_anchor = Some(id);
        }
        self.commands.selection_cursor = Some(id);
        self.clear_panel_selection();
        self.scroll_to_tab(id, cx);
        cx.notify();
    }

    fn step_shortcut_popup(&mut self, direction: Direction, cx: &mut Context<Self>) -> bool {
        if self.step_window_picker(direction == Direction::Next, cx)
            || self.step_menu_choice(direction, cx)
        {
            return true;
        }
        #[cfg(feature = "bookmarks")]
        if self.step_bookmark_menu(direction, cx) {
            return true;
        }
        #[cfg(feature = "history")]
        {
            self.history_panel
                .update(cx, |history, cx| history.step_history_menu(direction, cx))
        }
        #[cfg(not(feature = "history"))]
        false
    }

    pub(super) fn step_panel_selection(&mut self, direction: Direction, cx: &mut Context<Self>) {
        #[cfg(not(feature = "panels"))]
        {
            let _ = (direction, cx);
            return;
        }
        if self.nav_mode() == crate::browser::panel_nav::NavMode::Hidden {
            return;
        }
        let panels: Vec<_> = self
            .ordered_nav_targets()
            .into_iter()
            .map(|(target, _)| target)
            .collect();
        let from = self
            .selected_destination()
            .unwrap_or_else(|| self.navigation_panel_target());
        let next = adjacent_destination(&panels, from, direction, false).unwrap_or(from);
        self.reset_sidebar_selection(cx);
        self.reveal_nav_target(next);
        match next {
            PanelShortcutTarget::View(Destination::Tabs(panel)) => {
                self.commands.selected_panel = Some(panel)
            }
            auxiliary => self.commands.selected_auxiliary = Some(auxiliary),
        }
        cx.notify();
    }

    pub(super) fn selected_destination(&self) -> Option<PanelShortcutTarget> {
        self.commands
            .selected_panel
            .map(|panel| PanelShortcutTarget::View(Destination::Tabs(panel)))
            .or(self.commands.selected_auxiliary)
    }

    pub(in crate::browser) fn clear_panel_selection(&mut self) {
        self.commands.selected_panel = None;
        self.commands.selected_auxiliary = None;
    }

    pub(super) fn activate_sidebar_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.activate_shortcut_popup(window, cx) {
            return;
        }
        if let Some(destination) = self.selected_destination() {
            #[cfg(feature = "panels")]
            {
                self.hidden_panels_open = false;
            }
            self.reset_sidebar_selection(cx);
            self.activate_panel_target(destination, window, cx);
            return;
        }
        #[cfg(feature = "panels")]
        if std::mem::take(&mut self.hidden_panels_open) {
            cx.notify();
            return;
        }
        if self.sidebar_is_previewing_or_filtering() {
            self.activate_search_result(window, cx);
            return;
        }
        match self.sidebar_destination() {
            Destination::History => return self.activate_selected_history(window, cx),
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks => return self.activate_bookmark_selection(window, cx),
            Destination::Tabs(_) => {}
        }
        if let Some(tab) = self.shown_tab_targets().first().copied() {
            self.reset_sidebar_selection(cx);
            if tab == self.active && self.tree.is_parent(tab) {
                self.toggle_fold(tab, cx);
            } else {
                self.reveal_and_activate(tab, window, cx);
            }
        }
    }

    fn activate_shortcut_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.activate_picked_window(window, cx) || self.activate_menu_choice(window, cx) {
            return true;
        }
        #[cfg(feature = "bookmarks")]
        if self.activate_focused_bookmark_menu_item(window, cx) {
            return true;
        }
        #[cfg(feature = "history")]
        {
            self.history_panel.update(cx, |history, cx| {
                history.activate_focused_history_menu_item(cx)
            })
        }
        #[cfg(not(feature = "history"))]
        false
    }

    pub(super) fn reset_selection_or_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "bookmarks")]
        if self.dismiss_bookmark_context_menu(window, cx) {
            return;
        }
        if self.close_tab_menu(cx) || self.dismiss_history_menu(cx) {
            self.focus_content(window, cx);
            return;
        }
        if self.selection_count(cx) != 0 || self.selected_destination().is_some() {
            self.reset_sidebar_selection(cx);
            return;
        }
        if self.sidebar_search_has_query(cx) {
            self.clear_sidebar_search(window, cx);
            return;
        }
        #[cfg(feature = "bookmarks")]
        self.dismiss_bookmark_subpanel(window, cx);
        self.dismiss_shortcut_popups(window, cx);
    }

    fn dismiss_shortcut_popups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_tab_close(cx);
        self.close_window_picker(window, cx);
        #[cfg(feature = "bookmarks")]
        self.close_bookmark_popup(window, cx);
        self.close_panel_popup(window, cx);
        self.cancel_group_config(window, cx);
        self.close_nav_popups(window, cx);
        #[cfg(feature = "panels")]
        if std::mem::take(&mut self.hidden_panels_open) {
            cx.notify();
        }
    }

    pub(in crate::browser) fn reset_sidebar_selection(&mut self, cx: &mut Context<Self>) {
        self.clear_panel_selection();
        self.commands.selection_cursor = None;
        self.commands.selection_anchor = None;
        #[cfg(feature = "bookmarks")]
        if true {
            self.commands.bookmark_cursor = None;
        }
        self.commands.selection_locked = false;
        self.selection.clear();
        self.clear_search_cursor();
        #[cfg(feature = "bookmarks")]
        self.clear_bookmark_selection();
        #[cfg(feature = "history")]
        self.history_panel
            .update(cx, |history, cx| history.clear_selection(cx));
        self.close_tab_menu(cx);
        cx.notify();
    }

    pub(super) fn open_shortcut_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_destination().is_none() {
            if self.sidebar_search.needle().is_some() {
                self.open_search_result_menu(window, cx);
                return;
            }
            match self.sidebar_destination() {
                #[cfg(feature = "bookmarks")]
                Destination::Bookmarks => return self.open_selected_bookmark_menu(window, cx),
                Destination::History => return self.open_history_keyboard_menu(cx),
                Destination::Tabs(_) => {}
            }
        }
        let (target, anchor) =
            if let Some(PanelShortcutTarget::Auxiliary(id, _)) = self.commands.selected_auxiliary {
                (Target::Auxiliary(id), sidebar_menu_origin())
            } else if let Some(panel) = self.commands.selected_panel {
                (Target::Panel(panel), sidebar_menu_origin())
            } else {
                let Some(tab) = self.shown_tab_targets().first().copied() else {
                    return;
                };
                let row = self.tree.visible_row_index(self.active_panel, tab);
                let bounds = row.and_then(|row| self.commands.scroll.bounds_for_item(row));
                let anchor = bounds.map_or_else(sidebar_menu_origin, |bounds| bounds.bottom_left());
                (Target::Tab(tab), anchor)
            };
        self.open_tab_menu(target, anchor, window, cx);
    }

    pub(super) fn select_descendants(&mut self, include_parent: bool, cx: &mut Context<Self>) {
        let targets = self.command_targets();
        let Some(&first) = targets.first() else {
            return;
        };
        if !include_parent && self.tree.is_folded(first) {
            self.toggle_fold(first, cx);
        }
        let selected = descendant_selection(&self.tree, &targets, include_parent);
        if selected.is_empty() {
            return;
        }
        self.selection.clear();
        for tab in selected {
            self.selection.select_for_command(tab);
        }
        cx.notify();
    }
    pub(in crate::browser) fn select_tab_range(
        &mut self,
        scope: &[TabId],
        anchor: TabId,
        end: TabId,
    ) {
        if let Some(ids) = tab_range(scope, anchor, end) {
            self.selection.select_ids(ids.to_vec());
            self.commands.selection_anchor = Some(if ids.contains(&anchor) { anchor } else { end });
        }
    }

    pub(in crate::browser) fn render_selection_count(&self, cx: &App) -> Option<Div> {
        if !self.prefs.borrow().bool("sidebar.selection_count") {
            return None;
        }
        let count = self.selection_count(cx);
        (count != 0).then(|| {
            div()
                .absolute()
                .bottom(scaled_px(style::MARGIN))
                .right(scaled_px(style::MARGIN))
                .px_2()
                .rounded(scaled_px(style::RADIUS))
                .bg(style::active_bg())
                .text_color(style::active_fg())
                .text_size(style::count_font())
                .child(count.to_string())
        })
    }

    pub(super) fn selection_count(&self, _cx: &App) -> usize {
        match self.sidebar_destination() {
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks => self.selected_bookmark_ids().len(),
            #[cfg(feature = "history")]
            Destination::History => self.history_panel.read(_cx).selected_visit_count(),
            #[cfg(not(feature = "history"))]
            Destination::History => 0,
            Destination::Tabs(_) => self.selected_tabs().len().max(self.ranged_tabs().len()),
        }
    }
}

pub(super) fn sidebar_menu_origin() -> Point<Pixels> {
    point(
        scaled_px(style::MARGIN),
        scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT),
    )
}

fn descendant_selection(tree: &TabTree, targets: &[TabId], include_parent: bool) -> Vec<TabId> {
    if tree.is_flat() {
        return if include_parent {
            targets.to_vec()
        } else {
            Vec::new()
        };
    }
    if !include_parent {
        return targets
            .first()
            .into_iter()
            .flat_map(|&id| tree.branch(id).into_iter().skip(1))
            .collect();
    }
    tree.branch_roots(targets)
        .into_iter()
        .flat_map(|id| tree.branch(id))
        .collect()
}

fn numbered_tabs(tree: &TabTree, panel: PanelId, include_local_pins: bool) -> Vec<TabId> {
    let pins = if include_local_pins {
        tree.pins_in_scope(Some(panel))
    } else {
        Default::default()
    };
    pins.into_iter()
        .chain(tree.ordered_unpinned(Some(panel), false))
        .collect()
}

fn tab_range(scope: &[TabId], anchor: TabId, end: TabId) -> Option<&[TabId]> {
    let end = scope.iter().position(|&id| id == end)?;
    let start = scope.iter().position(|&id| id == anchor).unwrap_or(end);
    Some(&scope[start.min(end)..=start.max(end)])
}

fn next_selection(
    ids: &[TabId],
    cursor: Option<TabId>,
    active: TabId,
    direction: Direction,
    first_active: bool,
    cyclic: bool,
) -> Option<TabId> {
    let from = cursor.unwrap_or(active);
    let index = ids.iter().position(|&id| id == from);
    let next = match index {
        Some(index) if cursor.is_none() && first_active => Some(index),
        Some(index) => direction.adjacent(index, ids.len(), cyclic),
        None => direction.edge(ids.len()),
    }?;
    Some(ids[next])
}

#[cfg(test)]
mod tests {
    use super::{
        Direction, Placement, TabTree, descendant_selection, next_selection, numbered_tabs,
        tab_range,
    };

    #[test]
    fn flat_branch_selection_does_not_follow_stored_ancestry() {
        let mut tree = TabTree::default();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::FirstChildOf(10));
        tree.set_flat(true);
        assert_eq!(descendant_selection(&tree, &[10, 11], true), [10, 11]);
        assert_eq!(descendant_selection(&tree, &[10], true), [10]);
        assert!(descendant_selection(&tree, &[10], false).is_empty());
    }

    #[test]
    fn branch_selection_includes_disjoint_branches_without_duplicate_descendants() {
        let mut tree = TabTree::default();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::FirstChildOf(10));
        tree.insert(20, 0, Placement::PanelEnd);
        tree.insert(21, 0, Placement::FirstChildOf(20));
        assert_eq!(
            descendant_selection(&tree, &[10, 11, 20], true),
            [10, 11, 20, 21]
        );
        assert_eq!(descendant_selection(&tree, &[10, 11, 20], false), [11]);
    }

    #[test]
    fn numbered_tabs_count_only_local_pins_before_even_folded_rows() {
        let mut tree = TabTree::default();
        tree.insert(30, 1, Placement::PanelEnd);
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::FirstChildOf(10));
        tree.insert(12, 0, Placement::PanelEnd);
        tree.set_pinned(12, true);
        tree.set_pinned(30, true);
        tree.set_folded(10, true);

        assert_eq!(numbered_tabs(&tree, 0, true), [12, 10, 11]);
        assert_eq!(numbered_tabs(&tree, 0, false), [10, 11]);
        assert_eq!(numbered_tabs(&tree, 1, true).last(), Some(&30));
        assert!(numbered_tabs(&tree, 1, false).is_empty());
    }

    #[test]
    fn tab_range_preserves_preorder_in_both_directions() {
        let mut tree = TabTree::default();
        tree.insert(90, 0, Placement::PanelEnd);
        tree.insert(12, 0, Placement::FirstChildOf(90));
        tree.insert(7, 0, Placement::FirstChildOf(12));
        tree.insert(60, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::PanelEnd);
        let scope = tree.ordered_unpinned(Some(0), true);

        assert_eq!(tab_range(&scope, 12, 60), Some(&[12, 7, 60][..]));
        assert_eq!(tab_range(&scope, 60, 12), Some(&[12, 7, 60][..]));
        // An anchor outside the scope selects only the end; a missing end selects nothing.
        assert_eq!(tab_range(&scope, 999, 60), Some(&[60][..]));
        assert_eq!(tab_range(&scope, 12, 999), None);
    }

    #[test]
    fn keyboard_selection_starts_on_active_and_can_wrap() {
        let ids = [4, 7, 13];
        assert_eq!(
            next_selection(&ids, None, 7, Direction::Next, true, false),
            Some(7)
        );
        assert_eq!(
            next_selection(&ids, None, 7, Direction::Next, false, false),
            Some(13)
        );
        assert_eq!(
            next_selection(&ids, Some(13), 7, Direction::Next, false, false),
            None
        );
        assert_eq!(
            next_selection(&ids, Some(13), 7, Direction::Next, false, true),
            Some(4)
        );
        // Only the first step starts on the active tab.
        assert_eq!(
            next_selection(&ids, Some(7), 7, Direction::Next, true, false),
            Some(13)
        );
        // An active tab outside the list starts from the edge in the step direction.
        assert_eq!(
            next_selection(&ids, None, 99, Direction::Next, true, false),
            Some(4)
        );
        assert_eq!(
            next_selection(&ids, None, 99, Direction::Previous, true, false),
            Some(13)
        );
    }
}
