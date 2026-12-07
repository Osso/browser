use super::{PanelId, TabId, TabTree};

#[derive(Clone, Copy, Default)]
pub struct Expansion {
    pub auto_fold: bool,
    pub keep_recent: usize,
}

impl TabTree {
    pub fn recent_in_panel(&self, panel: PanelId) -> impl Iterator<Item = TabId> + '_ {
        let mut indexed = None;
        let mut lookups = 0;
        const DIRECT_LOOKUPS: usize = 32;
        self.recent_tabs.iter().rev().copied().filter(move |&id| {
            if lookups < DIRECT_LOOKUPS {
                lookups += 1;
                return self.panel(id) == Some(panel);
            }
            indexed
                .get_or_insert_with(|| {
                    self.iter_panel_tab_ids(panel, true)
                        .collect::<std::collections::HashSet<_>>()
                })
                .contains(&id)
        })
    }

    pub fn set_flat(&mut self, flat: bool) {
        self.flat = flat;
    }

    pub fn set_depth_limit(&mut self, limit: Option<usize>) -> bool {
        if self.depth_limit == limit {
            return false;
        }
        self.depth_limit = limit;
        self.enforce_depth_limit();
        true
    }

    pub(super) fn enforce_depth_limit(&mut self) {
        let Some(limit) = self.depth_limit else {
            return;
        };
        let mut path = Vec::new();
        for node in &mut self.nodes {
            while path.last().is_some_and(|&id| Some(id) != node.parent) {
                path.pop();
            }
            // Keep the original path for later descendants, but cap the resulting depth.
            let depth = path.len().min(limit);
            node.parent = depth.checked_sub(1).map(|parent| path[parent]);
            path.push(node.id);
        }
        let parents: std::collections::HashSet<_> =
            self.nodes.iter().filter_map(|node| node.parent).collect();
        for node in &mut self.nodes {
            node.folded &= parents.contains(&node.id);
        }
    }

    pub(super) fn clear_empty_fold(&mut self, id: Option<TabId>) {
        let Some(id) = id else { return };
        if let Some(index) = self.index(id).filter(|&index| !self.is_parent_at(index)) {
            self.nodes[index].folded = false;
        }
    }

    pub fn ancestors(&self, id: TabId) -> impl Iterator<Item = TabId> + '_ {
        self.ancestor_nodes(id).map(|node| node.id)
    }

    pub(super) fn ancestor_nodes(&self, id: TabId) -> impl Iterator<Item = &super::Node> + '_ {
        self.ancestor_nodes_at(self.index(id).unwrap_or(self.nodes.len()))
    }

    pub(super) fn ancestor_nodes_at(
        &self,
        index: usize,
    ) -> impl Iterator<Item = &super::Node> + '_ {
        let mut parent = self.nodes.get(index).and_then(|node| node.parent);
        let mut preceding = self.nodes[..index].iter().rev();
        std::iter::from_fn(move || {
            let wanted = parent?;
            let node = preceding.find(|node| node.id == wanted)?;
            parent = node.parent;
            Some(node)
        })
    }

    pub fn parent(&self, id: TabId) -> Option<TabId> {
        self.index(id).and_then(|index| self.nodes[index].parent)
    }

    pub fn is_folded(&self, id: TabId) -> bool {
        !self.flat && self.index(id).is_some_and(|index| self.nodes[index].folded)
    }

    pub fn folded_parents(&self) -> impl Iterator<Item = TabId> + '_ {
        self.nodes
            .iter()
            .filter(|node| !self.flat && node.folded)
            .map(|node| node.id)
    }

    pub fn is_hidden(&self, id: TabId) -> bool {
        !self.flat && self.ancestor_nodes(id).any(|node| node.folded)
    }

    pub fn activate(
        &mut self,
        id: TabId,
        previous: TabId,
        expansion: Expansion,
        auto_expand: bool,
    ) {
        let Some(index) = self.index(id) else { return };
        self.recent_tabs.retain(|tab| *tab != id);
        self.recent_tabs.push(id);
        self.note_tab_activity(index);
        self.reveal_ancestors(id, expansion);
        if auto_expand && self.is_folded(id) && !self.branch(id).contains(&previous) {
            self.expand(id, expansion);
        }
    }

    pub fn reveal_ancestors(&mut self, id: TabId, expansion: Expansion) {
        if self.flat {
            return;
        }
        let folded: Vec<_> = self
            .ancestor_nodes(id)
            .filter(|node| node.folded)
            .map(|node| node.id)
            .collect();
        for parent in folded.into_iter().rev() {
            self.expand(parent, expansion);
        }
    }

    pub fn fold(&mut self, id: TabId) {
        if self.flat {
            return;
        }
        let Some(index) = self.index(id) else { return };
        self.nodes[index].folded = self.is_parent_at(index);
    }

    pub fn expand(&mut self, id: TabId, expansion: Expansion) {
        let Some(index) = self.index(id) else { return };
        self.nodes[index].folded = false;
        self.note_tab_activity(index);
        if expansion.auto_fold {
            self.fold_other_branches(id, expansion.keep_recent);
        }
    }

    /// Flat rows have no parents, so this folds nothing in flat mode.
    fn fold_other_branches(&mut self, id: TabId, keep_recent: usize) {
        let mut branches = self.open_peer_recencies(id);
        branches.sort_by_key(|&(_, recency)| recency);
        let count = branches.len().saturating_sub(keep_recent);
        for (index, _) in branches.into_iter().take(count) {
            self.nodes[index].folded = true;
        }
    }

    fn open_peer_recencies(&self, id: TabId) -> Vec<(usize, u64)> {
        let level = self.level(id);
        let panel = self.panel(id).expect("expanded tab exists");
        let rows = self.unfolded_rows(panel);
        let indices = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| !node.pinned && node.panel == panel);
        rows.into_iter()
            .zip(indices)
            .filter(|(row, _)| row.id != id && row.level == level && row.is_parent && !row.folded)
            .map(|(row, (index, _))| (index, self.branch_recency_at(index, row.branch_len)))
            .collect()
    }

    fn branch_recency_at(&self, index: usize, descendants: usize) -> u64 {
        self.nodes[index..=index + descendants]
            .iter()
            .map(|node| node.last_used)
            .max()
            .unwrap_or(0)
    }

    fn note_tab_activity(&mut self, index: usize) {
        self.activity += 1;
        self.nodes[index].last_used = self.activity;
    }
}

#[cfg(test)]
mod tests {
    use super::{Expansion, TabTree};
    use crate::tabs::Placement;

    #[test]
    fn first_child_at_depth_limit_stays_in_folded_branch_order() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.set_pinned(1, true);
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::LastChildOf(10));
        tree.insert(12, 0, Placement::LastChildOf(10));
        tree.insert(20, 0, Placement::PanelEnd);
        tree.set_depth_limit(Some(1));
        tree.fold(10);

        tree.insert(13, 0, Placement::FirstChildOf(11));

        assert_eq!(
            tree.ordered_ids().collect::<Vec<_>>(),
            [1, 10, 11, 13, 12, 20]
        );
        assert_eq!(tree.pinned(), [1]);
        assert_eq!(tree.parent(13), Some(10));
        assert_eq!(tree.branch(11), [11]);
        assert!(tree.is_hidden(13));
        tree.expand(10, Expansion::default());
        assert_eq!(
            tree.rows(0)
                .iter()
                .map(|row| (row.id, row.level))
                .collect::<Vec<_>>(),
            [(10, 0), (11, 1), (13, 1), (12, 1), (20, 0)]
        );
    }

    #[test]
    fn auto_fold_folds_the_peer_branch_behind_leading_pins() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.set_pinned(1, true);
        for (id, parent) in [(10, None), (11, Some(10)), (20, None), (21, Some(20))] {
            let placement = parent.map_or(Placement::PanelEnd, Placement::LastChildOf);
            tree.insert(id, 0, placement);
        }
        tree.expand(
            20,
            Expansion {
                auto_fold: true,
                keep_recent: 0,
            },
        );
        assert_eq!(tree.folded_parents().collect::<Vec<_>>(), [10]);
        assert!(!tree.is_folded(1));
    }

    #[test]
    fn flat_mode_ignores_and_keeps_existing_folds() {
        let mut tree = TabTree::new();
        for (id, parent) in [(10, None), (11, Some(10)), (20, None), (21, Some(20))] {
            let placement = parent.map_or(Placement::PanelEnd, Placement::LastChildOf);
            tree.insert(id, 0, placement);
        }
        tree.fold(10);
        tree.set_flat(true);
        assert!(!tree.is_folded(10));
        assert_eq!(tree.folded_parents().count(), 0);
        // Folding while flat changes no stored fold.
        tree.fold(20);
        tree.set_flat(false);
        assert_eq!(tree.folded_parents().collect::<Vec<_>>(), [10]);
    }

    #[test]
    fn setting_the_same_depth_limit_reports_no_change() {
        let mut tree = TabTree::new();
        assert!(tree.set_depth_limit(Some(2)));
        assert!(!tree.set_depth_limit(Some(2)));
        assert!(tree.set_depth_limit(None));
    }
}
