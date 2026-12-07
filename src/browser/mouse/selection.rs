use std::collections::HashSet;

use super::*;

impl Browser {
    pub(super) fn select_modified_tab(
        &mut self,
        tab: TabId,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let scope = self.tab_selection_scope(tab);
        if !scope.contains(&tab) {
            return;
        }
        if modifiers.control {
            let seed = self.prefs.borrow().bool("mouse.ctrlSelAct");
            let existing = self.selection.in_selection_order();
            let ids = toggle_visible_tab(&scope, existing, self.active, tab, seed);
            let anchor = (!ids.is_empty()).then_some(tab);
            self.selection.select_ids(ids);
            self.commands.selection_anchor = anchor;
        } else {
            let seed = self.prefs.borrow().bool("mouse.shiftSelAct");
            let active = if seed { self.active } else { tab };
            let anchor = self
                .commands
                .selection_anchor
                .filter(|_| !self.selected_tabs().is_empty())
                .unwrap_or(active);
            self.select_tab_range(&scope, anchor, tab);
        }
        self.clear_panel_selection();
        self.clear_search_cursor();
        cx.notify();
    }

    pub(in crate::browser) fn tab_right_release(
        &mut self,
        tab: TabId,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let held = self.mouse.hold.take().is_some_and(|hold| hold.applied);
        let swept = self
            .mouse
            .right_sweep
            .take()
            .is_some_and(|sweep| sweep.swept);
        let auto_menu = self.prefs.borrow().bool("mouse.autoMenuMultiSel");
        if held || !plain_click(event.modifiers) {
            return;
        }
        if !swept || auto_menu || self.selected_tabs().len() <= 1 {
            let target = if swept {
                self.selected_tabs().first().copied().unwrap_or(tab)
            } else {
                tab
            };
            self.open_tab_menu(Target::Tab(target), event.position, window, cx);
        }
    }

    pub(in crate::browser) fn tab_middle_press(
        &mut self,
        tab: TabId,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefs = self.prefs.borrow();
        let pinned = self.tree.is_pinned(tab);
        let action = middle_action(&prefs, event.modifiers, pinned).to_owned();
        let sweep = action == "close" && !pinned && prefs.bool("mouse.multipleMiddleClose");
        drop(prefs);
        if sweep {
            let before = self.selected_tabs();
            self.selection.clear();
            self.commands.selection_anchor = None;
            self.mouse.range = Some(CloseRange {
                start: tab,
                end: tab,
                before,
            });
            cx.notify();
        } else {
            self.run_middle_action(tab, &action, window, cx);
        }
    }

    pub(in crate::browser) fn extend_close_range(
        &mut self,
        tab: TabId,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        match event.pressed_button {
            Some(MouseButton::Middle) => {
                if let Some(range) = &mut self.mouse.range {
                    range.end = tab;
                    cx.notify();
                }
            }
            Some(MouseButton::Right) => self.extend_right_sweep(tab, event.position.y, cx),
            _ => {}
        }
    }

    fn extend_right_sweep(&mut self, tab: TabId, y: Pixels, cx: &mut Context<Self>) {
        let Some(sweep) = self.mouse.right_sweep.as_ref() else {
            return;
        };
        if !sweep.swept && (y - sweep.press_y).abs() <= scaled_px(HOLD_SLOP) {
            return;
        }
        let start = sweep.start;
        let scope = self.tab_selection_scope(start);
        if !scope.contains(&tab) {
            return;
        }
        self.mouse.hold = None;
        if let Some(sweep) = self.mouse.right_sweep.as_mut() {
            sweep.swept = true;
        }
        let ids = ids_in_range(&scope, start, tab);
        let selected = self.expand_folded_sweep(ids);
        self.selection.select_ids(selected);
        self.commands.selection_anchor = Some(start);
        self.clear_panel_selection();
        self.clear_search_cursor();
        cx.notify();
    }

    fn expand_folded_sweep(&self, ids: &[TabId]) -> Vec<TabId> {
        if self.sidebar_search.needle().is_some() {
            return ids.to_vec();
        }
        self.tree.window_move_ids(ids)
    }

    pub(in crate::browser) fn ranged_tabs(&self) -> Vec<TabId> {
        let Some(range) = &self.mouse.range else {
            return Vec::new();
        };
        let scope = self.tab_selection_scope(range.start);
        ids_in_range(&scope, range.start, range.end).to_vec()
    }

    pub(super) fn finish_close_range(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible_range = self.ranged_tabs();
        let Some(range) = self.mouse.range.take() else {
            return;
        };
        let doomed = sweep_close_targets(visible_range, range.before, range.start);
        if !doomed.is_empty() {
            self.close_menu_tabs(&doomed, window, cx);
        }
    }
}

fn ids_in_range(ids: &[TabId], start: TabId, end: TabId) -> &[TabId] {
    let Some(start) = ids.iter().position(|&id| id == start) else {
        return &[];
    };
    let end = ids.iter().position(|&id| id == end).unwrap_or(start);
    &ids[start.min(end)..=start.max(end)]
}

fn toggle_visible_tab(
    scope: &[TabId],
    selected: impl IntoIterator<Item = TabId>,
    active: TabId,
    tab: TabId,
    seed: bool,
) -> Vec<TabId> {
    let visible: HashSet<_> = scope.iter().copied().collect();
    let mut ids: Vec<_> = selected
        .into_iter()
        .filter(|id| visible.contains(id))
        .collect();
    if let Some(index) = ids.iter().position(|&id| id == tab) {
        ids.remove(index);
        return ids;
    }
    let seed_active = seed && ids.is_empty() && active != tab && visible.contains(&active);
    ids.push(tab);
    ids.extend(seed_active.then_some(active));
    ids
}

fn sweep_close_targets(range: Vec<TabId>, prior: Vec<TabId>, start: TabId) -> Vec<TabId> {
    if range.as_slice() != [start] || prior.is_empty() {
        return range;
    }
    let add_start = (!prior.contains(&start)).then_some(start);
    prior.into_iter().chain(add_start).collect()
}

#[cfg(test)]
mod tests {
    use super::{ids_in_range, sweep_close_targets, toggle_visible_tab};

    #[test]
    fn ctrl_click_seeds_the_active_row_only_if_it_is_in_scope() {
        let visible = [7, 19, 3];
        assert_eq!(toggle_visible_tab(&visible, [], 7, 3, true), [3, 7]);
        assert_eq!(toggle_visible_tab(&visible, [], 7, 3, false), [3]);
        assert_eq!(toggle_visible_tab(&visible, [], 12, 3, true), [3]);
        assert_eq!(toggle_visible_tab(&visible, [7, 3], 7, 3, true), [7]);
        // Only the first Ctrl+click seeds the active row, and never twice.
        assert_eq!(toggle_visible_tab(&visible, [19], 7, 3, true), [19, 3]);
        assert_eq!(toggle_visible_tab(&visible, [], 3, 3, true), [3]);
        // Selected rows hidden by a filter or fold are dropped.
        assert_eq!(toggle_visible_tab(&visible, [42], 7, 3, false), [3]);
    }

    #[test]
    fn ctrl_click_keeps_click_order_when_rows_are_selected_bottom_first() {
        let visible = [7, 19, 3];
        let result = toggle_visible_tab(&visible, [3], 19, 7, false);
        assert_eq!(result, [3, 7]);
        assert_eq!(toggle_visible_tab(&visible, result, 19, 3, false), [7]);
    }

    #[test]
    fn a_middle_click_closes_the_prior_selection_but_a_sweep_replaces_it() {
        assert_eq!(sweep_close_targets(vec![19], vec![7, 3], 19), [7, 3, 19]);
        assert_eq!(sweep_close_targets(vec![19, 3], vec![7, 3], 19), [19, 3]);
        assert_eq!(sweep_close_targets(vec![3], vec![7, 3], 3), [7, 3]);
    }

    #[test]
    fn middle_sweep_uses_visible_order_in_both_directions() {
        let visible = [7, 19, 3, 12];
        assert_eq!(ids_in_range(&visible, 3, 7), &[7, 19, 3]);
        assert_eq!(ids_in_range(&visible, 19, 12), &[19, 3, 12]);
        assert_eq!(ids_in_range(&visible, 19, 2), &[19]);
    }
}
