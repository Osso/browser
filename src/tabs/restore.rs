//! Records and restores anchors around removed tree rows.

use std::collections::{HashMap, HashSet};

use super::{Drop, Node, PanelId, TabId, TabTree};

/// Position of a closed row relative to its original siblings.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub struct ClosedPosition {
    pub id: TabId,
    pub panel: PanelId,
    #[cfg(any(test, feature = "panels"))]
    pub depth: usize,
    parent: Option<TabId>,
    before: Option<TabId>,
    after: Option<TabId>,
    before_survivor: Option<TabId>,
    index: usize,
    branch_end: usize,
    pinned: bool,
    pub folded: bool,
}

impl ClosedPosition {
    pub fn remap_anchors(&mut self, ids: &HashMap<TabId, TabId>) {
        self.parent = self.parent.map(|id| ids.get(&id).copied().unwrap_or(id));
        self.before = self.before.map(|id| ids.get(&id).copied().unwrap_or(id));
        self.after = self.after.map(|id| ids.get(&id).copied().unwrap_or(id));
        self.before_survivor = self
            .before_survivor
            .map(|id| ids.get(&id).copied().unwrap_or(id));
    }

    #[cfg(any(test, feature = "panels"))]
    pub fn is_descendant_of(&self, parent: &Self) -> bool {
        self.index > parent.index && self.index < parent.branch_end
    }

    fn is_sibling(&self, node: &Node) -> bool {
        node.pinned == self.pinned
            && (self.pinned || (node.parent == self.parent && node.panel == self.panel))
    }

    fn capture_anchors(&mut self, nodes: &[Node], doomed: &HashSet<TabId>) {
        let mut next_siblings = nodes[self.branch_end..]
            .iter()
            .take_while(|node| !self.pinned || node.pinned)
            .filter(|node| self.is_sibling(node))
            .peekable();
        let surviving_child = nodes[self.index + 1..self.branch_end]
            .iter()
            .find(|child| child.parent == Some(self.id) && !doomed.contains(&child.id));
        let before = surviving_child.or_else(|| next_siblings.peek().copied());
        let before_survivor = next_siblings.find(|node| !doomed.contains(&node.id));
        let after = nodes[..self.index]
            .iter()
            .rev()
            .find(|node| self.is_sibling(node));
        self.before = before.map(|node| node.id);
        self.after = after.map(|node| node.id);
        self.before_survivor = before_survivor.map(|node| node.id);
    }
}

impl TabTree {
    #[cfg(test)]
    pub fn closed_position(&self, id: TabId, doomed: &HashSet<TabId>) -> ClosedPosition {
        let index = self.index(id).expect("close plan contains a live tab");
        self.closed_position_at(index, doomed)
    }

    pub fn closed_positions_in_tree_order<'a>(
        &'a self,
        doomed: &'a HashSet<TabId>,
    ) -> impl Iterator<Item = ClosedPosition> + 'a {
        let range = match doomed.len() {
            0 => 0..0,
            1 => {
                let id = *doomed.iter().next().unwrap();
                let index = self.index(id).expect("close plan contains a live tab");
                index..index + 1
            }
            _ => 0..self.nodes.len(),
        };
        range
            .filter(|&index| doomed.contains(&self.nodes[index].id))
            .map(|index| self.closed_position_at(index, doomed))
    }

    fn closed_position_at(&self, index: usize, doomed: &HashSet<TabId>) -> ClosedPosition {
        let node = &self.nodes[index];
        let branch_end = self.branch_end_at(index);
        let mut position = ClosedPosition {
            id: node.id,
            panel: node.panel,
            #[cfg(any(test, feature = "panels"))]
            depth: self.ancestor_nodes_at(index).count(),
            parent: node.parent,
            pinned: node.pinned,
            folded: node.folded,
            before: None,
            after: None,
            before_survivor: None,
            index,
            branch_end,
        };
        position.capture_anchors(&self.nodes, doomed);
        position
    }

    /// Places a newly created tab at its former location or an explicit drop.
    pub fn restore_position(
        &mut self,
        id: TabId,
        mut position: ClosedPosition,
        target: Option<Drop>,
    ) {
        if let Some(target) = target {
            self.move_branch(id, target);
        } else {
            self.restore_original_position(id, &mut position);
        }
        self.enforce_depth_limit();
    }

    fn restore_original_position(&mut self, id: TabId, position: &mut ClosedPosition) {
        let index = self.index(id).expect("restored tab exists");
        let mut node = self.nodes.remove(index);
        position.parent = position
            .parent
            .filter(|parent| self.eligible_opener(*parent, position.panel).is_some());
        node.parent = position.parent;
        node.pinned = position.pinned;
        let at = self.restore_index(position);
        self.nodes.insert(at, node);
    }

    fn restore_index(&self, position: &ClosedPosition) -> usize {
        let sibling = |id| {
            self.index(id)
                .filter(|index| position.is_sibling(&self.nodes[*index]))
        };
        if let Some(next) = position.before.and_then(sibling) {
            return next;
        }
        if let Some(previous) = position.after.and_then(sibling) {
            return self.branch_end_at(previous);
        }
        if let Some(next) = position.before_survivor.and_then(sibling) {
            return next;
        }
        if position.pinned {
            return self.nodes.iter().take_while(|node| node.pinned).count();
        }
        self.insertion_index(Drop {
            panel: position.panel,
            parent: position.parent,
            before: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::{CloseChildren, ClosePolicy, Placement};

    #[test]
    fn a_closed_row_is_a_descendant_only_of_its_closed_ancestors() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::PanelEnd);
        let doomed = HashSet::from([1, 2, 3, 4]);
        let [root, child, grandchild, sibling] =
            [1, 2, 3, 4].map(|id| tree.closed_position(id, &doomed));
        assert!(child.is_descendant_of(&root));
        assert!(grandchild.is_descendant_of(&root));
        assert!(grandchild.is_descendant_of(&child));
        assert!(!root.is_descendant_of(&root));
        assert!(!root.is_descendant_of(&child));
        assert!(!sibling.is_descendant_of(&root));
    }

    #[test]
    fn restoring_a_closed_tab_places_it_before_its_promoted_child() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        let position = tree.closed_position(1, &HashSet::from([1]));
        let policy = ClosePolicy {
            children: CloseChildren::None,
            ..ClosePolicy::default()
        };
        tree.remove(tree.plan_close(1, policy).unwrap());
        tree.insert(4, 0, Placement::PanelEnd);
        tree.restore_position(4, position, None);

        assert_eq!(tree.panel_tab_ids(0, false), [4, 2, 3]);
        assert_eq!(tree.parent_tab(2), None);
    }

    #[test]
    fn restoring_a_closed_child_keeps_its_live_parent_and_sibling_position() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        for id in [2, 3, 4] {
            tree.insert(id, 0, Placement::LastChildOf(1));
        }
        tree.insert(5, 0, Placement::PanelEnd);
        let position = tree.closed_position(3, &HashSet::from([3]));
        tree.remove(tree.plan_close(3, ClosePolicy::default()).unwrap());
        assert_eq!(tree.panel_tab_ids(0, false), [1, 2, 4, 5]);

        tree.insert(6, 0, Placement::PanelEnd);
        tree.restore_position(6, position, None);

        assert_eq!(tree.panel_tab_ids(0, false), [1, 2, 6, 4, 5]);
        assert_eq!(tree.parent_tab(6), Some(1));
    }

    #[test]
    fn restoring_a_closed_tab_skips_a_missing_next_sibling() {
        let mut tree = TabTree::new();
        for id in [1, 2, 3] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let position = tree.closed_position(1, &HashSet::from([1, 2]));
        for id in [1, 2] {
            tree.remove(tree.plan_close(id, ClosePolicy::default()).unwrap());
        }
        tree.insert(4, 0, Placement::PanelEnd);
        tree.restore_position(4, position, None);

        assert_eq!(tree.panel_tab_ids(0, false), [4, 3]);
    }

    #[test]
    fn restoring_prefers_the_live_next_sibling_over_the_previous_sibling() {
        let mut tree = TabTree::new();
        for id in [1, 2, 3, 4] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let position = tree.closed_position(2, &HashSet::from([2]));
        tree.remove(tree.plan_close(2, ClosePolicy::default()).unwrap());
        assert!(tree.move_branch(
            4,
            Drop {
                panel: 0,
                parent: None,
                before: Some(3),
            }
        ));
        assert_eq!(tree.panel_tab_ids(0, false), [1, 4, 3]);

        tree.insert(5, 0, Placement::PanelEnd);
        tree.restore_position(5, position, None);

        assert_eq!(tree.panel_tab_ids(0, false), [1, 4, 5, 3]);
        assert_eq!(tree.parent_tab(5), None);
    }

    #[test]
    fn restoring_prefers_the_previous_branch_over_the_next_surviving_sibling() {
        let mut tree = TabTree::new();
        for id in [1, 3, 4, 5] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(2, 0, Placement::LastChildOf(1));
        let position = tree.closed_position(3, &HashSet::from([3, 4]));
        for id in [3, 4] {
            tree.remove(tree.plan_close(id, ClosePolicy::default()).unwrap());
        }
        tree.insert(6, 0, Placement::PanelEnd);
        assert!(tree.move_branch(
            6,
            Drop {
                panel: 0,
                parent: None,
                before: Some(5),
            }
        ));
        assert_eq!(tree.panel_tab_ids(0, false), [1, 2, 6, 5]);

        tree.insert(7, 0, Placement::PanelEnd);
        tree.restore_position(7, position, None);

        assert_eq!(tree.panel_tab_ids(0, false), [1, 2, 7, 6, 5]);
        assert_eq!(tree.parent_tab(2), Some(1));
        assert_eq!(tree.parent_tab(7), None);
    }

    #[test]
    fn restoring_skips_a_sibling_moved_to_another_panel() {
        let mut tree = TabTree::new();
        for id in [1, 3, 4, 5] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(2, 0, Placement::LastChildOf(1));
        let position = tree.closed_position(3, &HashSet::from([3]));
        tree.remove(tree.plan_close(3, ClosePolicy::default()).unwrap());
        assert!(tree.move_branch(
            4,
            Drop {
                panel: 1,
                parent: None,
                before: None
            }
        ));
        tree.insert(6, 0, Placement::PanelEnd);
        tree.restore_position(6, position, None);

        assert_eq!(tree.panel_tab_ids(0, false), [1, 2, 6, 5]);
        assert_eq!(tree.panel_tab_ids(1, false), [4]);
        assert_eq!(tree.parent_tab(2), Some(1));
        assert_eq!(tree.parent_tab(6), None);
    }

    #[test]
    fn restoring_last_pin_uses_a_preceding_pin_from_another_panel() {
        let mut tree = TabTree::new();
        for (id, panel) in [(1, 0), (2, 1), (3, 0), (4, 1)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        tree.set_pinned(1, true);
        tree.set_pinned(2, true);
        let policy = ClosePolicy::default();
        let position = tree.closed_position(2, &HashSet::from([2]));
        tree.remove(tree.plan_close(2, policy).unwrap());
        tree.set_pinned(3, true);

        tree.insert(5, 1, Placement::PanelEnd);
        tree.restore_position(5, position, None);

        assert_eq!(tree.pinned(), [1, 5, 3]);
        assert_eq!(tree.pins_in_scope(Some(1)), [5]);
        assert_eq!(tree.panel_tab_ids(1, false), [4]);
    }

    #[test]
    fn close_batch_captures_positions_in_tree_order() {
        let mut tree = TabTree::new();
        for (id, panel) in [(10, 0), (20, 0), (30, 1), (40, 1)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        tree.set_pinned(30, true);
        tree.insert(21, 0, Placement::LastChildOf(20));
        tree.insert(22, 0, Placement::LastChildOf(21));
        tree.fold(20);
        for (doomed, ordered) in [
            (HashSet::new(), &[][..]),
            (HashSet::from([22]), &[22][..]),
            (HashSet::from([20, 22, 30, 40]), &[30, 20, 22, 40][..]),
        ] {
            assert!(tree.ordered_close_ids(&doomed).eq(ordered.iter().copied()));
            let expected: Vec<_> = ordered
                .iter()
                .map(|&id| tree.closed_position(id, &doomed))
                .collect();
            let positions: Vec<_> = tree.closed_positions_in_tree_order(&doomed).collect();
            assert_eq!(positions, expected);
        }
    }

    #[test]
    fn remapping_replaces_every_anchor_of_a_reopened_tab() {
        let mut tree = TabTree::new();
        for id in [1, 2, 3, 4] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let mut position = tree.closed_position(2, &HashSet::from([2, 3]));
        let anchors = |p: &ClosedPosition| (p.before, p.after, p.before_survivor);
        assert_eq!(anchors(&position), (Some(3), Some(1), Some(4)));
        position.remap_anchors(&HashMap::from([(1, 11), (3, 13), (4, 14)]));
        assert_eq!(anchors(&position), (Some(13), Some(11), Some(14)));
    }

    #[test]
    fn a_closed_child_is_not_the_restore_anchor_of_its_closed_parent() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::PanelEnd);
        let position = tree.closed_position(2, &HashSet::from([2, 3]));
        assert_eq!(position.depth, 0);
        assert_eq!(tree.closed_position(3, &HashSet::from([2, 3])).depth, 1);
        for id in [3, 2] {
            tree.remove(tree.plan_close(id, ClosePolicy::default()).unwrap());
        }
        let to_front = Drop {
            panel: 0,
            parent: None,
            before: Some(1),
        };
        assert!(tree.move_branch(4, to_front));
        tree.insert(5, 0, Placement::PanelEnd);
        tree.restore_position(5, position, None);
        assert_eq!(tree.panel_tab_ids(0, false), [5, 4, 1]);
    }

    #[test]
    fn a_restored_tab_respects_a_depth_limit_set_after_it_closed() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        let position = tree.closed_position(3, &HashSet::from([3]));
        tree.remove(tree.plan_close(3, ClosePolicy::default()).unwrap());
        tree.set_depth_limit(Some(1));
        tree.insert(4, 0, Placement::PanelEnd);
        tree.restore_position(4, position, None);
        assert_eq!(tree.parent_tab(4), Some(1));
    }
}
