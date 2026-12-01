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
        let active = self.active;
        self.visible_tab_ids(true)
            .contains(&active)
            .then_some(active)
            .into_iter()
            .collect()
    }

    pub(in crate::browser) fn tab_selection_scope(&self, tab: TabId) -> Vec<TabId> {
        let pinned = self.tree.is_pinned(tab);
        let mut ids = self.visible_tab_ids(pinned);
        ids.retain(|&id| self.tree.is_pinned(id) == pinned);
        ids
    }

    pub(in crate::browser) fn select_all_sidebar_rows(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_destination() == Destination::Bookmarks {
            self.select_all_bookmark_rows(false, cx);
            return;
        }
        let tabs = if self.sidebar_search.needle().is_some() {
            self.search_tab_ids()
        } else {
            self.numbered_tab_ids(false)
        };
        self.commands.selection_anchor = tabs.first().copied();
        self.selection.select_ids(tabs);
        self.clear_search_cursor();
        self.clear_panel_selection();
        cx.notify();
    }

    pub(super) fn toggle_sidebar_selection_lock(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() && self.visible_tab_ids(true).contains(&self.active) {
            self.selection.select_ids(vec![self.active]);
        }
        self.commands.selection_locked = !self.commands.selection_locked;
        cx.notify();
    }

    pub(super) fn step_selection(
        &mut self,
        direction: Direction,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn step_panel_selection(&mut self, direction: Direction, cx: &mut Context<Self>) {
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
            .unwrap_or_else(|| self.current_panel_target());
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
        if let Some(destination) = self.selected_destination() {
            self.reset_sidebar_selection(cx);
            self.activate_panel_target(destination, window, cx);
            return;
        }
        if self.sidebar_is_previewing_or_filtering() {
            self.activate_search_result(window, cx);
            return;
        }
        match self.sidebar_destination() {
            Destination::History => return self.activate_selected_history(window, cx),
            Destination::Bookmarks => return self.activate_bookmark_selection(window, cx),
            Destination::Tabs(_) => {}
        }
        if let Some(tab) = self.command_targets().first().copied() {
            self.reset_sidebar_selection(cx);
            if tab == self.active && self.tree.is_parent(tab) {
                self.toggle_fold(tab, cx);
            } else {
                self.reveal_and_activate(tab, window, cx);
            }
        }
    }

    pub(super) fn reset_selection_or_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.selection_count(cx) != 0 || self.selected_destination().is_some();
        self.reset_sidebar_selection(cx);
        if !selected && self.sidebar_search_has_query(cx) {
            self.clear_sidebar_search(window, cx);
        }
    }

    pub(in crate::browser) fn reset_sidebar_selection(&mut self, cx: &mut Context<Self>) {
        self.clear_panel_selection();
        self.commands.selection_cursor = None;
        self.commands.selection_anchor = None;
        self.commands.bookmark_cursor = None;
        self.commands.selection_locked = false;
        self.selection.clear();
        self.clear_search_cursor();
        self.replace_bookmark_selection(&[], None, cx);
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
                let Some(tab) = self.command_targets().first().copied() else {
                    return;
                };
                let row = self
                    .tree
                    .rows(self.active_panel)
                    .iter()
                    .position(|row| row.id == tab);
                let bounds = row.and_then(|row| self.commands.scroll.bounds_for_item(row));
                let anchor = bounds.map_or_else(sidebar_menu_origin, |bounds| bounds.bottom_left());
                (Target::Tab(tab), anchor)
            };
        self.open_tab_menu(target, anchor, window, cx);
    }

    pub(super) fn select_descendants(&mut self, include_parent: bool, cx: &mut Context<Self>) {
        let Some(parent) = self.command_targets().first().copied() else {
            return;
        };
        let branch = self.tree.branch(parent);
        self.selection.clear();
        for id in branch.into_iter().skip(usize::from(!include_parent)) {
            self.selection.select_for_command(id);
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

    fn selection_count(&self, cx: &App) -> usize {
        match self.sidebar_destination() {
            Destination::Bookmarks => self.selected_bookmark_ids().len(),
            Destination::History => self.history_panel.read(cx).selected_visit_count(),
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

fn numbered_tabs(tree: &TabTree, panel: PanelId, include_local_pins: bool) -> Vec<TabId> {
    let pins = include_local_pins
        .then(|| tree.pins_in_scope(Some(panel)))
        .unwrap_or_default();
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
    use super::{Direction, Placement, TabTree, next_selection, numbered_tabs};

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
    }
}
