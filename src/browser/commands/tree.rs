use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::{Browser, Destination, TabId, TreeMove};
use crate::tabs::{Direction, Drop, PanelId, PinSlot, Row, TabTree};
use gpui_kit::{Context, Window};

const MOVE_SELECTION_GRACE: Duration = Duration::from_millis(300);

impl Browser {
    #[cfg(feature = "panels")]
    pub(super) fn move_numbered_selection(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.tree.command_move_ids(&self.command_targets());
        let local_pins = self.command_pins_are_local();
        let moved = self
            .tree
            .move_numbered_command_tabs(&items, panel, local_pins);
        self.finish_command_items_move(&moved, window, cx);
    }

    pub(super) fn move_selection_to_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected_tabs();
        let Some(panel) = selected.first().and_then(|&tab| self.tree.panel(tab)) else {
            return;
        };
        if self.tree.is_pinned(self.active) {
            return;
        }
        let mut items = self.tree.command_move_ids(&selected);
        let local_pins = self.command_pins_are_local();
        items.retain(|&id| id != self.active && !(local_pins && self.tree.is_pinned(id)));
        let target = self.drop_beside_active(panel, &items);
        self.selection.clear();
        let moved = self.tree.move_command_items(&items, target);
        if !moved.is_empty()
            && let Some(parent) = target.parent
        {
            self.tree.set_folded(parent, false);
        }
        self.finish_command_items_move(&moved, window, cx);
        cx.notify();
    }

    pub(super) fn command_pins_are_local(&self) -> bool {
        self.prefs.borrow().str("tabs.pinned_position") == "panel"
    }

    fn finish_command_items_move(
        &mut self,
        moved: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_idle_sleep_tabs(moved.iter().copied(), cx);
        if let Some(&first) = moved.first() {
            let active = if moved.contains(&self.active) {
                self.active
            } else {
                first
            };
            self.finish_tab_move(active, window, cx);
        }
    }

    fn drop_beside_active(&self, panel: PanelId, items: &[TabId]) -> Drop {
        if self.tree.panel(self.active) == Some(panel) {
            let before = self
                .tree
                .children(self.active)
                .find(|id| !items.contains(id));
            return Drop {
                panel,
                parent: Some(self.active),
                before,
            };
        }
        // A tab cannot have a parent in another panel.
        let active_panel = self.tree.panel(self.active);
        let comes_after_active = self
            .panel_ids()
            .into_iter()
            .take_while(|&id| id != panel)
            .any(|id| Some(id) == active_panel);
        let before = if comes_after_active {
            self.tree
                .panel_tab_ids(panel, false)
                .into_iter()
                .find(|&id| self.tree.parent(id).is_none() && !items.contains(&id))
        } else {
            None
        };
        Drop {
            panel,
            parent: None,
            before,
        }
    }

    pub(super) fn move_command_selection(
        &mut self,
        movement: TreeMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.command_targets();
        let Some(first) = targets.first().copied() else {
            return;
        };
        let Some(panel) = self.tree.panel(first) else {
            return;
        };
        if matches!(movement, TreeMove::Start | TreeMove::End) {
            return self.move_command_panel_edge(&targets, panel, movement, window, cx);
        }
        let pinned = self.tree.is_pinned(first);
        if targets.iter().any(|&id| self.tree.is_pinned(id) != pinned) {
            return;
        }
        let vertical = matches!(movement, TreeMove::Up | TreeMove::Down);
        if self.tree.is_flat() && !vertical {
            return;
        }
        let roots = self.tree.branch_roots(&targets);
        if vertical {
            self.retain_vertical_selection(&roots);
        }
        let scope = MoveScope {
            local_pins: self.command_pins_are_local(),
            shown_panel: self.global_unpin_panel(),
        };
        let moves = move_selected_roots(&mut self.tree, &roots, movement, scope);
        self.finish_tree_command(moves, movement, window, cx);
    }

    fn move_command_panel_edge(
        &mut self,
        targets: &[TabId],
        panel: PanelId,
        movement: TreeMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = targets[0];
        if self.tree.is_pinned(first) {
            return;
        }
        let items = if targets.len() == 1 && !self.tree.is_flat() {
            self.tree.branch(first)
        } else {
            self.tree.command_move_ids(targets)
        };
        let start = matches!(movement, TreeMove::Start);
        let moved = self.tree.move_command_tabs_to_edge(&items, panel, start);
        self.finish_command_items_move(&moved, window, cx);
    }

    fn retain_vertical_selection(&mut self, roots: &[TabId]) {
        let moved: Vec<_> = roots.iter().flat_map(|&id| self.tree.branch(id)).collect();
        if moved.len() < 2 && self.selected_tabs().is_empty() {
            return;
        }
        self.commands.selection_anchor = moved.first().copied();
        self.selection.select_ids(moved);
        self.commands.selection_reset_after = Some(Instant::now() + MOVE_SELECTION_GRACE);
    }

    pub(in crate::browser) fn tab_selection_reset_locked(&self) -> bool {
        self.commands.selection_locked
            || self
                .commands
                .selection_reset_after
                .is_some_and(|deadline| Instant::now() < deadline)
    }

    fn global_unpin_panel(&self) -> PanelId {
        match self.sidebar_destination() {
            Destination::Tabs(panel) => panel,
            _ => self
                .panel_ids()
                .first()
                .copied()
                .unwrap_or(self.active_panel),
        }
    }

    fn finish_tree_command(
        &mut self,
        moves: Vec<TabId>,
        movement: TreeMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in moves {
            self.tree.reveal(id);
            self.inherit_reparented_color(id, movement);
            self.finish_tab_move(id, window, cx);
        }
        cx.notify();
    }

    fn inherit_reparented_color(&mut self, id: TabId, movement: TreeMove) {
        let outdent = matches!(movement, TreeMove::Outdent);
        let inherit = self.prefs.borrow().bool("tabs.inherit_custom_color");
        if !inherit || !(outdent || matches!(movement, TreeMove::Indent)) {
            return;
        }
        let Some(parent) = self.tree.parent(id) else {
            return;
        };
        let color = self.tabs.get(&parent).and_then(|tab| tab.color);
        let color = color.or_else(|| {
            outdent
                .then(|| self.tabs.get(&id).and_then(|tab| tab.color))
                .flatten()
        });
        if let Some(color) = color {
            for member in self.tree.branch(id) {
                self.update_tab(member, |tab| tab.color = Some(color));
            }
        }
    }
}

#[derive(Clone, Copy)]
struct MoveScope {
    local_pins: bool,
    shown_panel: PanelId,
}

fn move_selected_roots(
    tree: &mut TabTree,
    roots: &[TabId],
    movement: TreeMove,
    scope: MoveScope,
) -> Vec<TabId> {
    let Some(&first) = roots.first() else {
        return Vec::new();
    };
    if matches!(movement, TreeMove::Up | TreeMove::Down) {
        if tree.is_pinned(first) {
            return move_pinned_rows(tree, roots, movement, scope);
        }
        return move_rows_vertically(tree, roots, movement, scope);
    }
    if matches!(movement, TreeMove::Indent) {
        return indent_rows(tree, roots);
    }
    roots
        .iter()
        .rev()
        .copied()
        .filter(|&id| tree.reposition(id, movement))
        .collect()
}

fn move_rows_vertically(
    tree: &mut TabTree,
    roots: &[TabId],
    movement: TreeMove,
    scope: MoveScope,
) -> Vec<TabId> {
    let first_id = roots[0];
    let Some(panel) = tree.panel(first_id) else {
        return Vec::new();
    };
    let rows = tree.rows(panel);
    let Some(index) = rows.iter().position(|row| row.id == first_id) else {
        return Vec::new();
    };
    let first = rows[index];
    let carried: HashSet<_> = roots.iter().flat_map(|&id| tree.branch(id)).collect();
    let next = match movement {
        TreeMove::Up => rows[..index]
            .iter()
            .rev()
            .find(|row| !carried.contains(&row.id)),
        _ => rows[index + 1..]
            .iter()
            .find(|row| !carried.contains(&row.id)),
    };
    let Some(next) = next else {
        return move_at_edge(tree, roots, movement, scope, first);
    };
    let destination = match movement {
        TreeMove::Up => drop_above(tree, &rows, first, *next),
        _ => drop_below(tree, &rows, &carried, first, *next),
    };
    roots
        .iter()
        .copied()
        .filter(|&id| tree.move_branch(id, destination))
        .collect()
}

fn move_at_edge(
    tree: &mut TabTree,
    roots: &[TabId],
    movement: TreeMove,
    scope: MoveScope,
    first: Row,
) -> Vec<TabId> {
    if matches!(movement, TreeMove::Up) {
        return pin_all_branches(tree, roots, first.panel, scope.local_pins);
    }
    roots
        .iter()
        .rev()
        .copied()
        .filter(|&id| tree.reposition(id, movement))
        .collect()
}

fn pin_all_branches(
    tree: &mut TabTree,
    roots: &[TabId],
    panel: PanelId,
    local_pins: bool,
) -> Vec<TabId> {
    let scope = local_pins.then_some(panel);
    let pins = tree.pins_in_scope(scope);
    let slot = pins
        .last()
        .map_or(PinSlot::End, |&last| PinSlot::After(last));
    let tabs: Vec<_> = roots.iter().flat_map(|&id| tree.branch(id)).collect();
    tree.pin_at(&tabs, slot);
    tabs
}

fn move_pinned_rows(
    tree: &mut TabTree,
    roots: &[TabId],
    movement: TreeMove,
    scope: MoveScope,
) -> Vec<TabId> {
    let (edge, direction) = match movement {
        TreeMove::Up => (roots[0], Direction::Previous),
        _ => (roots[roots.len() - 1], Direction::Next),
    };
    let pin_panel = if scope.local_pins {
        tree.panel(edge)
    } else {
        None
    };
    let pins = tree.pins_in_scope(pin_panel);
    let Some(index) = pins.iter().position(|&tab| tab == edge) else {
        return Vec::new();
    };
    if let Some(next) = direction.adjacent(index, pins.len(), false) {
        let slot = match direction {
            Direction::Previous => PinSlot::Before(pins[next]),
            Direction::Next => PinSlot::After(pins[next]),
        };
        tree.pin_at(roots, slot);
    } else if direction == Direction::Next {
        unpin_at_panel_start(tree, roots, pin_panel.unwrap_or(scope.shown_panel));
    } else {
        return Vec::new();
    }
    roots.to_vec()
}

fn unpin_at_panel_start(tree: &mut TabTree, roots: &[TabId], panel: PanelId) {
    for &id in roots.iter().rev() {
        tree.set_pinned(id, false);
        if tree.panel(id) != Some(panel) {
            let before = tree.ordered_unpinned(Some(panel), false).first().copied();
            tree.move_branch(
                id,
                Drop {
                    panel,
                    before,
                    parent: None,
                },
            );
        }
    }
}

fn drop_above(tree: &TabTree, rows: &[Row], first: Row, previous: Row) -> Drop {
    if previous.level > first.level {
        let parent_level = previous.level - first.level - 1;
        let parent = tree.ancestors(previous.id).nth(parent_level);
        let before = next_sibling(tree, rows, previous.id, parent, &HashSet::new());
        return Drop {
            panel: first.panel,
            parent,
            before,
        };
    }
    Drop {
        panel: first.panel,
        parent: tree.parent(previous.id),
        before: Some(previous.id),
    }
}

fn drop_below(
    tree: &TabTree,
    rows: &[Row],
    carried: &HashSet<TabId>,
    first: Row,
    next: Row,
) -> Drop {
    let parent = tree.parent(first.id);
    if next.level < first.level
        && let Some(parent_id) = parent
    {
        let ancestor = tree.parent(parent_id);
        let before = next_sibling(tree, rows, parent_id, ancestor, carried);
        return Drop {
            panel: first.panel,
            parent: ancestor,
            before,
        };
    }
    if next.is_parent && !next.folded {
        let before = tree.children(next.id).find(|id| !carried.contains(id));
        return Drop {
            panel: first.panel,
            parent: Some(next.id),
            before,
        };
    }
    let parent = tree.parent(next.id);
    let before = next_sibling(tree, rows, next.id, parent, carried);
    Drop {
        panel: first.panel,
        parent,
        before,
    }
}

fn next_sibling(
    tree: &TabTree,
    rows: &[Row],
    from: TabId,
    parent: Option<TabId>,
    excluded: &HashSet<TabId>,
) -> Option<TabId> {
    rows.iter()
        .skip_while(|row| row.id != from)
        .skip(1)
        .find(|row| tree.parent(row.id) == parent && !excluded.contains(&row.id))
        .map(|row| row.id)
}

fn indent_rows(tree: &mut TabTree, roots: &[TabId]) -> Vec<TabId> {
    let mut changes = Vec::new();
    for &id in roots {
        let Some(panel) = tree.panel(id).filter(|_| !tree.is_pinned(id)) else {
            continue;
        };
        let parent = tree.parent(id);
        let ordered = tree.ordered_unpinned(Some(panel), false);
        let previous = ordered
            .iter()
            .take_while(|&&row| row != id)
            .filter(|&&row| tree.parent(row) == parent)
            .last();
        let Some(&previous) = previous else { continue };
        if let Some(destination) = indent_parent(&changes, roots, previous) {
            changes.push((
                id,
                Drop {
                    panel,
                    parent: Some(destination),
                    before: None,
                },
            ));
        }
    }
    changes
        .into_iter()
        .filter_map(|(id, destination)| tree.move_branch(id, destination).then_some(id))
        .collect()
}

fn indent_parent(changes: &[(TabId, Drop)], roots: &[TabId], previous: TabId) -> Option<TabId> {
    if roots.contains(&previous) {
        changes.iter().find(|(id, _)| *id == previous)?.1.parent
    } else {
        Some(previous)
    }
}

#[cfg(test)]
mod tests {
    use super::{MoveScope, TabTree, TreeMove, move_selected_roots};
    use crate::tabs::Placement;

    const LOCAL: MoveScope = MoveScope {
        local_pins: true,
        shown_panel: 0,
    };

    #[test]
    fn a_selected_branch_crosses_the_pin_boundary_as_an_ordered_block() {
        let mut tree = TabTree::new();
        for id in [5, 10, 20, 30] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(11, 0, Placement::FirstChildOf(10));
        tree.set_pinned(5, true);
        move_selected_roots(&mut tree, &[10, 20], TreeMove::Up, LOCAL);
        assert_eq!(tree.pins_in_scope(Some(0)), [5, 10, 11, 20]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [30]);
        move_selected_roots(&mut tree, &[10, 11, 20], TreeMove::Down, LOCAL);
        assert_eq!(tree.pins_in_scope(Some(0)), [5]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [10, 11, 20, 30]);
    }

    #[test]
    fn selected_siblings_indent_and_outdent_together_in_order() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30, 40] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(21, 0, Placement::LastChildOf(20));
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Indent, LOCAL);
        assert_eq!(tree.parent(20), Some(10));
        assert_eq!(tree.parent(30), Some(10));
        assert_eq!(tree.branch(10), [10, 20, 21, 30]);
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Outdent, LOCAL);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [10, 20, 21, 30, 40]);
        assert_eq!(tree.parent(30), None);
        assert_eq!(tree.parent(21), Some(20));
    }

    #[test]
    fn selected_branches_move_past_a_folded_row_without_entering_it() {
        let mut tree = TabTree::new();
        for id in [5, 10, 20, 30, 40, 50] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.set_pinned(5, true);
        tree.insert(21, 0, Placement::LastChildOf(20));
        tree.insert(41, 0, Placement::LastChildOf(40));
        tree.set_folded(40, true);

        let moved = move_selected_roots(&mut tree, &[20, 30], TreeMove::Down, LOCAL);

        assert_eq!(moved, [20, 30]);
        assert_eq!(tree.pins_in_scope(Some(0)), [5]);
        assert_eq!(
            tree.ordered_unpinned(Some(0), false),
            [10, 40, 41, 20, 21, 30, 50]
        );
        assert_eq!(
            tree.ordered_unpinned(Some(0), true),
            [10, 40, 20, 21, 30, 50]
        );
        assert_eq!(tree.branch(40), [40, 41]);
        assert!(tree.is_folded(40));
        assert_eq!(tree.branch(20), [20, 21]);
        assert_eq!(tree.parent(20), None);
        assert_eq!(tree.parent(30), None);
    }

    #[test]
    fn a_group_moves_below_one_visible_row_and_keeps_internal_branches() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30, 40] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(21, 0, Placement::LastChildOf(20));
        tree.insert(41, 0, Placement::LastChildOf(40));
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Down, LOCAL);
        assert_eq!(tree.branch(40), [40, 20, 21, 30, 41]);
        assert_eq!(tree.parent(21), Some(20));
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Up, LOCAL);
        assert_eq!(
            tree.ordered_unpinned(Some(0), false),
            [10, 20, 21, 30, 40, 41]
        );
    }

    const GLOBAL: MoveScope = MoveScope {
        local_pins: false,
        shown_panel: 0,
    };

    fn tree_of(edges: &[(u64, Option<u64>)]) -> TabTree {
        let mut tree = TabTree::new();
        for &(id, parent) in edges {
            let placement = parent.map_or(Placement::PanelEnd, Placement::LastChildOf);
            tree.insert(id, 0, placement);
        }
        tree
    }

    #[test]
    fn moving_up_below_a_deeper_branch_enters_it_one_level_at_a_time() {
        let mut tree = tree_of(&[(10, None), (11, Some(10)), (12, Some(11)), (20, None)]);
        move_selected_roots(&mut tree, &[20], TreeMove::Up, LOCAL);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [10, 11, 12, 20]);
        assert_eq!(tree.parent(20), Some(10));
        let mut tree = tree_of(&[
            (10, None),
            (11, Some(10)),
            (12, Some(11)),
            (13, Some(12)),
            (14, Some(10)),
        ]);
        move_selected_roots(&mut tree, &[14], TreeMove::Up, LOCAL);
        assert_eq!(tree.parent(14), Some(11));
    }

    #[test]
    fn moving_the_last_child_down_outdents_it_in_place() {
        let mut tree = tree_of(&[(10, None), (11, Some(10)), (12, Some(10)), (20, None)]);
        move_selected_roots(&mut tree, &[12], TreeMove::Down, LOCAL);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [10, 11, 12, 20]);
        assert_eq!(tree.parent(12), None);
    }

    #[test]
    fn moving_down_skips_carried_rows_when_choosing_the_next_slot() {
        let mut tree = tree_of(&[(10, None), (20, None), (21, Some(20)), (22, Some(20))]);
        let moved = move_selected_roots(&mut tree, &[10, 21], TreeMove::Down, LOCAL);
        assert_eq!(moved, [10, 21]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [20, 10, 21, 22]);
        let mut tree = tree_of(&[(10, None), (20, None), (30, None), (40, None)]);
        let moved = move_selected_roots(&mut tree, &[10, 30], TreeMove::Down, LOCAL);
        assert_eq!(moved, [10, 30]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [20, 10, 30, 40]);
    }

    #[test]
    fn indent_uses_the_previous_sibling_and_skips_pins() {
        let mut tree = tree_of(&[(10, None), (11, Some(10)), (20, None), (9, None)]);
        tree.set_pinned(9, true);
        assert_eq!(
            move_selected_roots(&mut tree, &[20], TreeMove::Indent, LOCAL),
            [20]
        );
        assert_eq!(tree.parent(20), Some(10));
        assert!(move_selected_roots(&mut tree, &[9], TreeMove::Indent, LOCAL).is_empty());
        assert_eq!((tree.pinned(), tree.parent(9)), (vec![9], None));
    }

    #[test]
    fn a_tab_moved_up_into_local_pins_follows_its_own_panel_pins() {
        let mut tree = TabTree::new();
        tree.insert(5, 0, Placement::PanelEnd);
        tree.insert(6, 1, Placement::PanelEnd);
        tree.insert(10, 0, Placement::PanelEnd);
        tree.set_pinned(5, true);
        tree.set_pinned(6, true);
        move_selected_roots(&mut tree, &[10], TreeMove::Up, LOCAL);
        assert_eq!(tree.pinned(), [5, 10, 6]);
    }

    #[test]
    fn selected_pins_move_up_before_the_pin_above_the_first() {
        let mut tree = TabTree::new();
        for id in [1, 2, 3, 4] {
            tree.insert(id, 0, Placement::PanelEnd);
            tree.set_pinned(id, true);
        }
        move_selected_roots(&mut tree, &[2, 3], TreeMove::Up, LOCAL);
        assert_eq!(tree.pinned(), [2, 3, 1, 4]);
    }

    #[test]
    fn the_last_pin_moves_down_into_its_panel_or_the_shown_panel() {
        for (scope, panel_0, panel_1) in [
            (LOCAL, vec![40], vec![5, 30]),
            (GLOBAL, vec![5, 40], vec![30]),
        ] {
            let mut tree = TabTree::new();
            tree.insert(5, 1, Placement::PanelEnd);
            tree.insert(30, 1, Placement::PanelEnd);
            tree.insert(40, 0, Placement::PanelEnd);
            tree.set_pinned(5, true);
            move_selected_roots(&mut tree, &[5], TreeMove::Down, scope);
            assert!(tree.pinned().is_empty());
            assert_eq!(tree.ordered_unpinned(Some(0), false), panel_0);
            assert_eq!(tree.ordered_unpinned(Some(1), false), panel_1);
        }
    }

    #[test]
    fn moving_past_a_sibling_swaps_places_under_the_same_parent() {
        let mut tree = tree_of(&[(10, None), (20, None)]);
        assert_eq!(
            move_selected_roots(&mut tree, &[20], TreeMove::Up, LOCAL),
            [20]
        );
        assert_eq!(tree.ordered_unpinned(Some(0), false), [20, 10]);
        let mut tree = tree_of(&[(10, None), (11, Some(10)), (12, Some(10))]);
        move_selected_roots(&mut tree, &[11], TreeMove::Down, LOCAL);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [10, 12, 11]);
        assert_eq!(tree.parent(11), Some(10));
    }

    #[test]
    fn last_children_moved_down_together_outdent_in_order() {
        let mut tree = tree_of(&[(10, None), (11, Some(10)), (12, Some(10))]);
        move_selected_roots(&mut tree, &[11, 12], TreeMove::Down, LOCAL);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [10, 11, 12]);
        assert_eq!((tree.parent(11), tree.parent(12)), (None, None));
    }

    #[test]
    fn the_first_pin_cannot_move_up_and_an_unpinned_pin_leads_its_panel() {
        let mut tree = TabTree::new();
        for id in [1, 2, 40] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.set_pinned(1, true);
        tree.set_pinned(2, true);
        assert!(move_selected_roots(&mut tree, &[1], TreeMove::Up, LOCAL).is_empty());
        assert_eq!(tree.pinned(), [1, 2]);
        move_selected_roots(&mut tree, &[2], TreeMove::Down, LOCAL);
        assert_eq!(tree.pinned(), [1]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [2, 40]);
    }
}
