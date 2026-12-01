use super::super::style::{self, scaled_px};
use super::*;

impl Browser {
    pub(super) fn visible_tab_ids(&self, include_pinned: bool) -> Vec<TabId> {
        let mut ids = if include_pinned {
            self.tree.pinned()
        } else {
            Vec::new()
        };
        ids.extend(self.tree.ordered_unpinned(Some(self.active_panel), true));
        ids
    }

    pub(in crate::browser) fn selected_tabs(&self) -> Vec<TabId> {
        let mut ids = self.tree.pinned();
        ids.extend(self.tree.ordered_unpinned(None, false));
        ids.retain(|&id| self.selection.contains(id));
        ids
    }

    pub(super) fn command_targets(&self) -> Vec<TabId> {
        let selected = self.selected_tabs();
        if selected.is_empty() {
            vec![self.active]
        } else {
            selected
        }
    }

    pub(super) fn step_selection(
        &mut self,
        direction: Direction,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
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
            self.selection.select_range(&self.tree, self.active, id);
        } else {
            self.selection.clear();
            self.selection.toggle(&self.tree, id);
        }
        self.commands.selection_cursor = Some(id);
        self.commands.selected_panel = None;
        self.scroll_to_tab(id, cx);
        cx.notify();
    }

    pub(super) fn step_panel_selection(&mut self, direction: Direction, cx: &mut Context<Self>) {
        let panels: Vec<_> = (0..PANELS.len())
            .filter(|&panel| self.panel_shown(panel))
            .collect();
        let from = self.commands.selected_panel.unwrap_or(self.active_panel);
        let Some(index) = panels.iter().position(|&panel| panel == from) else {
            return;
        };
        let Some(next) = direction.adjacent(index, panels.len(), true) else {
            return;
        };
        self.selection.clear();
        self.commands.selected_panel = Some(panels[next]);
        cx.notify();
    }

    pub(super) fn activate_sidebar_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.commands.selected_panel;
        let tab = self.selected_tabs().first().copied();
        self.reset_sidebar_selection(cx);
        if let Some(panel) = panel {
            self.select_panel(panel, window, cx);
        } else if let Some(tab) = tab {
            self.reveal_and_activate(tab, window, cx);
        }
    }

    pub(super) fn reset_sidebar_selection(&mut self, cx: &mut Context<Self>) {
        self.commands.selected_panel = None;
        self.commands.selection_cursor = None;
        self.commands.selection_locked = false;
        self.selection.clear();
        self.close_tab_menu(cx);
        cx.notify();
    }

    pub(super) fn open_shortcut_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (target, anchor) = if let Some(panel) = self.commands.selected_panel {
            (
                Target::Panel(panel),
                point(
                    scaled_px(style::MARGIN),
                    scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT),
                ),
            )
        } else {
            let tab = self.command_targets()[0];
            let row = self
                .tree
                .rows(self.active_panel)
                .iter()
                .position(|row| row.id == tab);
            let bounds = row.and_then(|row| self.commands.scroll.bounds_for_item(row));
            let anchor = bounds.map_or_else(
                || {
                    point(
                        scaled_px(style::MARGIN),
                        scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT),
                    )
                },
                |bounds| bounds.bottom_left(),
            );
            (Target::Tab(tab), anchor)
        };
        self.open_tab_menu(target, anchor, window, cx);
    }

    pub(super) fn select_descendants(&mut self, include_parent: bool, cx: &mut Context<Self>) {
        let parent = self.command_targets()[0];
        let branch = self.tree.branch(parent);
        self.selection.clear();
        for id in branch.into_iter().skip(usize::from(!include_parent)) {
            self.selection.select_for_command(id);
        }
        cx.notify();
    }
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
    use super::{Direction, next_selection};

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
