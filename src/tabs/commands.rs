use super::{Drop, Expansion, PanelId, TabId, TabSelection, TabTree};

mod move_items;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Previous,
    Next,
}

impl Direction {
    pub fn adjacent(self, index: usize, len: usize, cyclic: bool) -> Option<usize> {
        if len == 0 {
            return None;
        }
        match self {
            Self::Previous if index > 0 => Some(index - 1),
            Self::Previous if cyclic => Some(len - 1),
            Self::Next if index + 1 < len => Some(index + 1),
            Self::Next if cyclic => Some(0),
            _ => None,
        }
    }

    pub fn edge(self, len: usize) -> Option<usize> {
        match self {
            Self::Previous => len.checked_sub(1),
            Self::Next => (len > 0).then_some(0),
        }
    }
}

#[derive(Clone, Copy)]
pub enum TreeMove {
    Up,
    Down,
    Indent,
    Outdent,
    Start,
    End,
}

impl TabSelection {
    pub fn select_for_command(&mut self, id: TabId) {
        self.selected.insert(id);
        self.anchor = Some(id);
    }
}

impl TabTree {
    pub fn is_flat(&self) -> bool {
        self.flat
    }

    pub fn expand_command_branch(&mut self, id: TabId, expansion: Expansion) {
        let mut path = vec![id];
        let mut expansion_len = path.len();
        if !self.flat {
            for ancestor in self.ancestor_nodes(id) {
                path.push(ancestor.id);
                if ancestor.folded {
                    expansion_len = path.len();
                }
            }
        }
        path.truncate(expansion_len);
        for branch in path.into_iter().rev() {
            self.expand(branch, expansion);
        }
    }

    pub fn is_hidden_by_fold(&self, id: TabId) -> bool {
        self.ancestor_nodes(id).any(|node| node.folded)
    }

    pub fn ordered_unpinned(&self, panel: Option<PanelId>, visible_only: bool) -> Vec<TabId> {
        let includes_panel = |candidate| panel.is_none_or(|panel| candidate == panel);
        if visible_only {
            return self
                .iter_visible_nodes(true)
                .filter(|(_, node)| !node.pinned && includes_panel(node.panel))
                .map(|(_, node)| node.id)
                .collect();
        }
        self.nodes
            .iter()
            .filter(|node| !node.pinned && includes_panel(node.panel))
            .map(|node| node.id)
            .collect()
    }

    pub fn reveal(&mut self, id: TabId) {
        let Some(index) = self.index(id) else { return };
        let mut parent = self.nodes[index].parent;
        for node in self.nodes[..index].iter_mut().rev() {
            let Some(wanted) = parent else { break };
            if node.id == wanted {
                node.folded = false;
                parent = node.parent;
            }
        }
    }

    pub fn set_folded(&mut self, id: TabId, folded: bool) {
        if let Some(index) = self.index(id)
            && self.is_parent_at(index)
        {
            self.nodes[index].folded = folded;
        }
    }

    pub fn fold_inactive(&mut self, panel: PanelId, active: TabId) {
        let rows = self.unfolded_rows(panel);
        let active_index = rows.iter().position(|row| row.id == active);
        let nodes = self
            .nodes
            .iter_mut()
            .filter(|node| !node.pinned && node.panel == panel);
        let mut hidden_end = 0;
        for (index, (row, node)) in rows.into_iter().zip(nodes).enumerate() {
            if index < hidden_end {
                continue;
            }
            let branch = index..=index + row.branch_len;
            if row.folded {
                hidden_end = branch.end() + 1;
            }
            // Only branches visible before this command are eligible for folding.
            let contains_active = active_index.is_some_and(|active| branch.contains(&active));
            if row.is_parent && !contains_active {
                node.folded = true;
            }
        }
    }

    pub fn reposition(&mut self, id: TabId, movement: TreeMove) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        if self.nodes[index].pinned {
            return self.reposition_pinned(index, movement);
        }
        let destination = self.command_drop(index, movement);
        if let Some(drop) = destination {
            return self.move_branch(id, drop);
        }
        if matches!(movement, TreeMove::Up) && index == self.panel_start(self.nodes[index].panel) {
            self.set_pinned(id, true);
            return true;
        }
        false
    }

    fn command_drop(&self, index: usize, movement: TreeMove) -> Option<Drop> {
        let node = &self.nodes[index];
        let panel = node.panel;
        let previous = || {
            self.nodes[..index]
                .iter()
                .rev()
                .find(|item| same_siblings(item, node))
        };
        let (parent, before) = match movement {
            TreeMove::Up => (node.parent, Some(previous()?.id)),
            TreeMove::Down => self.command_down_destination(index)?,
            TreeMove::Outdent => self.outdent_destination(node.parent?)?,
            TreeMove::Indent => (Some(previous()?.id), None),
            TreeMove::Start => (None, Some(self.nodes[self.panel_start(panel)].id)),
            TreeMove::End => (None, None),
        };
        Some(Drop {
            panel,
            parent,
            before,
        })
    }

    fn command_down_destination(&self, index: usize) -> Option<(Option<TabId>, Option<TabId>)> {
        let node = &self.nodes[index];
        let end = self.branch_end_at(index);
        if self
            .nodes
            .get(end)
            .is_some_and(|next| same_siblings(next, node))
        {
            return Some((node.parent, self.sibling_at(self.branch_end_at(end), index)));
        }
        self.outdent_destination(node.parent?)
    }

    fn sibling_at(&self, candidate: usize, index: usize) -> Option<TabId> {
        let node = self.nodes.get(candidate)?;
        same_siblings(node, &self.nodes[index]).then_some(node.id)
    }

    fn outdent_destination(&self, parent: TabId) -> Option<(Option<TabId>, Option<TabId>)> {
        let index = self.index(parent)?;
        let before = self.sibling_at(self.branch_end_at(index), index);
        Some((self.nodes[index].parent, before))
    }

    fn reposition_pinned(&mut self, index: usize, movement: TreeMove) -> bool {
        let next = index + 1;
        let target = match movement {
            TreeMove::Up => index.checked_sub(1),
            TreeMove::Down if self.nodes.get(next).is_some_and(|node| node.pinned) => Some(next),
            TreeMove::Down => {
                self.set_pinned(self.nodes[index].id, false);
                return true;
            }
            _ => None,
        };
        let Some(target) = target else { return false };
        self.nodes.swap(index, target);
        true
    }
}

fn same_siblings(left: &super::Node, right: &super::Node) -> bool {
    !left.pinned && left.panel == right.panel && left.parent == right.parent
}

#[cfg(test)]
mod tests {
    use super::{Direction, Expansion, TabSelection, TabTree, TreeMove};
    use crate::tabs::Placement;

    #[test]
    fn command_expansion_opens_hidden_ancestors_and_auto_folds_other_branches() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(3));
        tree.insert(5, 0, Placement::PanelEnd);
        tree.insert(6, 0, Placement::LastChildOf(5));
        tree.fold(1);
        tree.fold(3);
        tree.expand_command_branch(
            3,
            Expansion {
                auto_fold: true,
                keep_recent: 0,
            },
        );
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 2, 3, 4, 5]);
        assert!(!tree.is_folded(3));
        assert!(tree.is_folded(5));
    }

    #[test]
    fn auto_fold_keeps_recent_open_branches_without_counting_folded_ones() {
        let mut tree = TabTree::new();
        for (parent, child) in [(1, 2), (3, 4), (5, 6)] {
            tree.insert(parent, 0, Placement::PanelEnd);
            tree.insert(child, 0, Placement::LastChildOf(parent));
        }
        let manual = Expansion {
            auto_fold: false,
            keep_recent: 0,
        };
        tree.expand(1, manual);
        // Branch 3 is used more recently than branch 1, then folded.
        tree.expand(3, manual);
        tree.fold(3);
        tree.fold(5);
        tree.expand(
            5,
            Expansion {
                auto_fold: true,
                keep_recent: 1,
            },
        );
        // Like Sidebery, only open peers compete for the kept slot.
        assert!(!tree.is_folded(1));
        assert!(tree.is_folded(3));
        assert!(!tree.is_folded(5));
    }

    #[test]
    fn expansion_updates_activity_only_from_the_outermost_fold_to_the_target() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        for (id, parent) in [(2, 1), (3, 2), (4, 3), (5, 4)] {
            tree.insert(id, 0, Placement::LastChildOf(parent));
        }
        tree.fold(2);
        tree.fold(4);
        tree.expand_command_branch(
            5,
            Expansion {
                auto_fold: false,
                keep_recent: 0,
            },
        );
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert_eq!(
            tree.nodes
                .iter()
                .map(|node| node.last_used)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 4]
        );
        tree.fold(2);
        tree.set_flat(true);
        tree.expand_command_branch(
            5,
            Expansion {
                auto_fold: false,
                keep_recent: 0,
            },
        );
        assert_eq!(
            tree.nodes
                .iter()
                .map(|node| node.last_used)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 5]
        );
        assert!(tree.is_hidden_by_fold(5));
    }

    #[test]
    fn flatten_selected_branches_to_the_shallowest_targets_parent() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(3));
        tree.insert(5, 0, Placement::LastChildOf(1));
        tree.insert(6, 0, Placement::LastChildOf(5));
        tree.fold(5);
        tree.flatten_command_tabs(&[3, 5]);
        assert_eq!(tree.branch(1), [1, 2, 3, 4, 5, 6]);
        assert_eq!(tree.children(1).collect::<Vec<_>>(), [2, 3, 4, 5, 6]);
        assert!(!tree.is_folded(5));
    }

    #[test]
    fn sorting_a_local_pin_uses_only_pins_from_its_panel() {
        let mut tree = TabTree::new();
        for (id, panel) in [(50, 1), (40, 1), (30, 1), (10, 1), (2, 2), (1, 2)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        for pin in [50, 40, 2, 1] {
            tree.set_pinned(pin, true);
        }
        tree.sort_branches(&[50], true, |left, right| left.cmp(&right));
        assert_eq!(tree.pinned(), [40, 50, 2, 1]);
        assert_eq!(tree.panel_tab_ids(1, false), [30, 10]);
    }

    #[test]
    fn moving_pins_swaps_neighbors_and_unpins_at_the_end() {
        let mut tree = TabTree::new();
        for (id, panel) in [(1, 0), (2, 1), (3, 0)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        tree.set_pinned(1, true);
        tree.set_pinned(2, true);

        assert!(!tree.reposition(1, TreeMove::Up));
        assert!(tree.reposition(1, TreeMove::Down));
        assert_eq!(tree.pinned(), [2, 1]);
        assert!(tree.reposition(1, TreeMove::Down));
        assert_eq!(tree.pinned(), [2]);
        assert_eq!(tree.panel_tab_ids(0, false), [1, 3]);
    }

    #[test]
    fn moving_down_unpins_when_the_last_pin_is_the_last_tab() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.set_pinned(1, true);

        assert!(tree.reposition(1, TreeMove::Down));
        assert!(tree.pinned().is_empty());
        assert_eq!(tree.panel_tab_ids(0, false), [1]);
    }

    #[test]
    fn command_moves_handle_first_child_and_outdent_at_last_sibling() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::PanelEnd);
        let before = tree.clone();
        assert!(!tree.reposition(2, TreeMove::Up));
        assert!(!tree.reposition(2, TreeMove::Indent));
        assert_eq!(tree, before);
        assert!(tree.reposition(2, TreeMove::Down));
        assert_eq!(tree.parent(2), None);
        assert_eq!(tree.branch(2), [2, 3]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 2, 3, 4]);
        assert!(tree.reposition(2, TreeMove::End));
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 4, 2, 3]);
        assert!(tree.reposition(2, TreeMove::Start));
        assert_eq!(tree.ordered_unpinned(Some(0), false), [2, 3, 1, 4]);
    }

    #[test]
    fn command_moves_keep_descendants_attached() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::FirstChildOf(2));
        assert_eq!(tree.branch(2), [2, 4, 3]);
        assert!(tree.reposition(2, TreeMove::Indent));
        assert_eq!(tree.branch(1), [1, 2, 4, 3]);
        assert!(tree.reposition(2, TreeMove::Outdent));
        assert_eq!(tree.branch(1), [1]);
        assert!(tree.reposition(2, TreeMove::Up));
        assert_eq!(tree.ordered_unpinned(Some(0), false), [2, 4, 3, 1]);
        assert!(tree.reposition(2, TreeMove::Down));
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 2, 4, 3]);
    }

    #[test]
    fn moving_down_skips_the_entire_folded_sibling_branch() {
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.set_pinned(10, true);
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::LastChildOf(4));
        tree.insert(6, 0, Placement::LastChildOf(1));
        tree.fold(2);
        tree.fold(4);

        assert!(tree.reposition(2, TreeMove::Down));
        assert_eq!(tree.pinned(), [10]);
        assert_eq!(tree.children(1).collect::<Vec<_>>(), [4, 2, 6]);
        assert_eq!(tree.branch(4), [4, 5]);
        assert_eq!(tree.branch(2), [2, 3]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 4, 5, 2, 3, 6]);
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 4, 2, 6]);
        assert!(tree.is_folded(2));
        assert!(tree.is_folded(4));
    }

    #[test]
    fn fold_inactive_respects_original_visibility_and_hidden_active_tab() {
        let mut tree = TabTree::new();
        for root in [1, 4, 7] {
            tree.insert(root, 0, Placement::PanelEnd);
            tree.insert(root + 1, 0, Placement::LastChildOf(root));
            tree.insert(root + 2, 0, Placement::LastChildOf(root + 1));
        }
        tree.fold(1);
        tree.fold(4);
        tree.insert(10, 1, Placement::PanelEnd);
        tree.insert(11, 1, Placement::LastChildOf(10));
        tree.fold_inactive(0, 3);
        assert_eq!(tree.folded_parents().collect::<Vec<_>>(), [1, 4, 7, 8]);
        tree.set_flat(true);
        tree.fold_inactive(1, 3);
        tree.set_flat(false);
        assert!(!tree.is_folded(10));
        tree.set_folded(1, false);
        assert!(!tree.is_folded(2));
        tree.set_folded(4, false);
        assert!(!tree.is_folded(5));
    }

    #[test]
    fn explicit_reveal_clears_stored_ancestor_folds_even_in_flat_mode() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::LastChildOf(4));
        for id in [1, 2, 4] {
            tree.fold(id);
        }
        tree.set_flat(true);
        assert!(!tree.is_hidden(5));
        assert!(tree.is_hidden_by_fold(5));
        tree.reveal(5);
        assert!(!tree.is_hidden_by_fold(5));
        assert!(tree.is_hidden_by_fold(3));
        tree.set_flat(false);
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 2, 4, 5]);
        tree.reveal(999);
        assert!(tree.is_folded(2));
    }

    #[test]
    fn panel_sort_keeps_branches_and_fold_inactive_preserves_active_ancestors() {
        let mut tree = TabTree::new();
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(4, 0, Placement::LastChildOf(2));
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(1));
        tree.sort_branches(&[2, 4, 1, 3], false, |left, right| left.cmp(&right));
        tree.fold_inactive(0, 4);
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 2, 4]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 3, 2, 4]);
        tree.reveal(3);
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 3, 2, 4]);
    }

    #[test]
    fn steps_and_edges_of_an_empty_list_select_nothing() {
        for cyclic in [false, true] {
            assert_eq!(Direction::Next.adjacent(0, 0, cyclic), None);
            assert_eq!(Direction::Previous.adjacent(0, 0, cyclic), None);
        }
        assert_eq!(Direction::Next.edge(0), None);
        assert_eq!(Direction::Previous.edge(0), None);
        assert_eq!(Direction::Next.edge(3), Some(0));
    }

    #[test]
    fn a_command_selection_becomes_the_range_anchor() {
        let mut selection = TabSelection::default();
        selection.select_for_command(4);
        selection.select_for_command(7);
        assert_eq!(selection.anchor, Some(7));
        assert!(selection.contains(4) && selection.contains(7));
    }

    #[test]
    fn moving_up_ignores_rows_of_other_panels_and_swaps_pins() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 1, Placement::PanelEnd);
        // The first tab of panel 1 has no sibling above it, so it becomes a pin.
        assert!(tree.reposition(2, TreeMove::Up));
        assert_eq!(tree.pinned(), [2]);
        tree.set_pinned(1, true);
        assert_eq!(tree.pinned(), [2, 1]);
        assert!(tree.reposition(1, TreeMove::Up));
        assert_eq!(tree.pinned(), [1, 2]);
        assert!(!tree.reposition(1, TreeMove::Up));
    }
}
