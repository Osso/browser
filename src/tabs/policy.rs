use super::{Node, PanelId, TabId, TabTree};

#[derive(Clone, Copy, Default)]
pub struct Expansion {
    pub auto_fold: bool,
    pub keep_recent: usize,
}

impl TabTree {
    pub fn recent_in_panel(&self, panel: PanelId) -> impl Iterator<Item = TabId> + '_ {
        self.recent_tabs
            .iter()
            .rev()
            .copied()
            .filter(move |&id| self.panel(id) == Some(panel))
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
            match node
                .parent
                .and_then(|parent| path.iter().position(|id| *id == parent))
            {
                Some(depth) => path.truncate(depth + 1),
                None => path.clear(),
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
        if let Some(index) = self.index(id).filter(|_| !self.is_parent(id)) {
            self.nodes[index].folded = false;
        }
    }

    pub fn ancestors(&self, id: TabId) -> impl Iterator<Item = TabId> + '_ {
        std::iter::successors(self.parent(id), |parent| self.parent(*parent))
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
        self.ancestors(id).any(|parent| self.is_folded(parent))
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
        let folded: Vec<_> = self
            .ancestors(id)
            .filter(|parent| self.is_folded(*parent))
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
        self.nodes[index].folded = self.is_parent(id);
    }

    pub fn expand(&mut self, id: TabId, expansion: Expansion) {
        let Some(index) = self.index(id) else { return };
        self.nodes[index].folded = false;
        self.note_tab_activity(index);
        if expansion.auto_fold {
            self.fold_other_branches(id, expansion.keep_recent);
        }
    }

    fn fold_other_branches(&mut self, id: TabId, keep_recent: usize) {
        let level = self.level(id);
        let panel = self.panel(id);
        let mut branches: Vec<_> = self
            .nodes
            .iter()
            .filter(|node| self.is_other_open_branch(node, id, panel, level))
            .map(|node| node.id)
            .collect();
        branches.sort_by_key(|branch| self.branch_recency(*branch));
        let count = branches.len().saturating_sub(keep_recent);
        for branch in branches.into_iter().take(count) {
            self.fold(branch);
        }
    }

    fn is_other_open_branch(
        &self,
        node: &Node,
        id: TabId,
        panel: Option<PanelId>,
        level: usize,
    ) -> bool {
        let same_level = Some(node.panel) == panel && self.level(node.id) == level;
        node.id != id && same_level && !node.folded && self.is_parent(node.id)
    }

    fn branch_recency(&self, id: TabId) -> u64 {
        let branch = self.branch(id);
        branch
            .iter()
            .filter_map(|id| self.index(*id))
            .map(|index| self.nodes[index].last_used)
            .max()
            .unwrap_or(0)
    }

    fn note_tab_activity(&mut self, index: usize) {
        self.activity += 1;
        self.nodes[index].last_used = self.activity;
    }
}
