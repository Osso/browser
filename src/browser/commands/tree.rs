use std::collections::HashSet;

use super::{Browser, TabId, TreeMove};
use crate::tabs::{Drop, Row, TabTree};
use gpui_kit::{Context, Window};

impl Browser {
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
        let pinned = self.tree.is_pinned(first);
        if targets.iter().any(|&id| self.tree.is_pinned(id) != pinned) {
            return;
        }
        let roots = self.tree.branch_roots(&targets);
        let moves = move_selected_roots(&mut self.tree, &roots, movement);
        for id in moves {
            self.tree.reveal(id);
            self.finish_tab_move(id, window, cx);
        }
    }
}

fn move_selected_roots(tree: &mut TabTree, roots: &[TabId], movement: TreeMove) -> Vec<TabId> {
    let Some(&first) = roots.first() else {
        return Vec::new();
    };
    let orders_rows = matches!(movement, TreeMove::Up | TreeMove::Down);
    if orders_rows && !tree.is_pinned(first) {
        return move_rows_vertically(tree, roots, movement);
    }
    if matches!(movement, TreeMove::Indent) {
        return indent_rows(tree, roots);
    }
    let reverse = matches!(
        movement,
        TreeMove::Outdent | TreeMove::Down | TreeMove::Start
    );
    let mut ordered = roots.to_vec();
    if reverse {
        ordered.reverse();
    }
    ordered
        .into_iter()
        .filter(|&id| tree.reposition(id, movement))
        .collect()
}

fn move_rows_vertically(tree: &mut TabTree, roots: &[TabId], movement: TreeMove) -> Vec<TabId> {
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
        return move_at_edge(tree, roots, movement);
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

fn move_at_edge(tree: &mut TabTree, roots: &[TabId], movement: TreeMove) -> Vec<TabId> {
    let reverse = matches!(movement, TreeMove::Down);
    let mut roots = roots.to_vec();
    if reverse {
        roots.reverse();
    }
    roots
        .into_iter()
        .filter(|&id| tree.reposition(id, movement))
        .collect()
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
    use super::*;
    use crate::tabs::Placement;

    #[test]
    fn selected_siblings_indent_and_outdent_together_in_order() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30, 40] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(21, 0, Placement::LastChildOf(20));
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Indent);
        assert_eq!(tree.parent(20), Some(10));
        assert_eq!(tree.parent(30), Some(10));
        assert_eq!(tree.branch(10), [10, 20, 21, 30]);
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Outdent);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [10, 20, 21, 30, 40]);
        assert_eq!(tree.parent(30), None);
        assert_eq!(tree.parent(21), Some(20));
    }

    #[test]
    fn a_group_moves_below_one_visible_row_and_keeps_internal_branches() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30, 40] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(21, 0, Placement::LastChildOf(20));
        tree.insert(41, 0, Placement::LastChildOf(40));
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Down);
        assert_eq!(tree.branch(40), [40, 20, 21, 30, 41]);
        assert_eq!(tree.parent(21), Some(20));
        move_selected_roots(&mut tree, &[20, 30], TreeMove::Up);
        assert_eq!(
            tree.ordered_unpinned(Some(0), false),
            [10, 20, 21, 30, 40, 41]
        );
    }
}
