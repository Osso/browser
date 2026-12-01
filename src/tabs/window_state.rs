use std::collections::HashSet;

use crate::engine::TabId;

use super::TabTree;

impl TabTree {
    pub fn ids(&self) -> impl Iterator<Item = TabId> + '_ {
        self.nodes.iter().map(|node| node.id)
    }

    /// Sidebery includes hidden descendants when a folded tab is selected.
    pub fn window_move_ids(&self, ids: &[TabId]) -> Vec<TabId> {
        let mut selected: HashSet<_> = ids.iter().copied().collect();
        let folded = self
            .nodes
            .iter()
            .filter(|node| node.folded && ids.contains(&node.id));
        for node in folded {
            selected.extend(self.branch(node.id));
        }
        self.ids().filter(|id| selected.contains(id)).collect()
    }

    /// Detach these exact tabs, preserving internal links in the moved set.
    pub fn detach_tabs(&mut self, ids: &[TabId]) -> Self {
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut moved = Self {
            nodes: self
                .nodes
                .iter()
                .filter(|node| selected.contains(&node.id))
                .cloned()
                .collect(),
        };
        for node in &mut moved.nodes {
            node.parent = node.parent.filter(|id| selected.contains(id));
        }
        for &id in ids {
            if let Some(plan) = self.plan_close(id, false) {
                self.remove(plan);
            }
        }
        self.unfold_leaves();
        moved.unfold_leaves();
        moved
    }

    pub fn append_tabs(&mut self, incoming: Self) {
        for node in incoming.nodes {
            let index = if node.pinned {
                self.nodes.iter().take_while(|node| node.pinned).count()
            } else {
                self.panel_end(node.panel)
            };
            self.nodes.insert(index, node);
        }
    }

    fn unfold_leaves(&mut self) {
        let parents: HashSet<_> = self.nodes.iter().filter_map(|node| node.parent).collect();
        for node in &mut self.nodes {
            node.folded &= parents.contains(&node.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tabs::{Placement, TabTree};

    #[test]
    fn window_move_preserves_folded_subtree_and_outdents_survivors() {
        let mut source = TabTree::new();
        source.insert(10, 1, Placement::PanelEnd);
        source.insert(11, 1, Placement::LastChildOf(10));
        source.insert(12, 1, Placement::LastChildOf(11));
        source.insert(13, 1, Placement::LastChildOf(10));
        source.insert(20, 0, Placement::PanelEnd);
        source.set_pinned(20, true);
        source.toggle_fold(11);

        let ids = source.window_move_ids(&[20, 11, 11, 99]);
        assert_eq!(ids, [20, 11, 12]);
        let mut target = TabTree::new();
        target.insert(30, 1, Placement::PanelEnd);
        target.append_tabs(source.detach_tabs(&ids));
        assert_eq!(target.pinned(), [20]);
        assert_eq!(target.branch(11), [11, 12]);
        let rows = target.rows(1);
        assert_eq!((rows[0].id, rows[1].id, rows[1].level), (30, 11, 0));
        assert!(rows[1].folded);
        assert_eq!(source.branch(10), [10, 13]);

        let ids = source.window_move_ids(&[10]);
        target.append_tabs(source.detach_tabs(&ids));
        assert_eq!(source.rows(1)[0].level, 0);
        assert_eq!(target.branch(10), [10]);
    }
}
