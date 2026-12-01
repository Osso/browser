use super::{Drop, PanelId, TabId, TabTree};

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

impl TabTree {
    pub(super) fn first_child_placement(
        &self,
        opener: TabId,
        panel: PanelId,
    ) -> (Option<TabId>, usize) {
        self.eligible_opener(opener, panel).map_or_else(
            || (None, self.panel_start(panel)),
            |_| (Some(opener), self.index(opener).expect("valid opener") + 1),
        )
    }

    pub fn ordered_unpinned(&self, panel: Option<PanelId>, visible_only: bool) -> Vec<TabId> {
        let includes_panel = |candidate| panel.is_none_or(|panel| candidate == panel);
        if visible_only {
            return self
                .visible_unpinned()
                .into_iter()
                .filter_map(|(_, node)| includes_panel(node.panel).then_some(node.id))
                .collect();
        }
        self.nodes
            .iter()
            .filter(|node| !node.pinned && includes_panel(node.panel))
            .map(|node| node.id)
            .collect()
    }

    pub fn reveal(&mut self, id: TabId) {
        let mut ancestor = self.parent(id);
        while let Some(index) = ancestor.and_then(|id| self.index(id)) {
            self.nodes[index].folded = false;
            ancestor = self.nodes[index].parent;
        }
    }

    pub fn set_folded(&mut self, id: TabId, folded: bool) {
        if self.is_parent(id)
            && let Some(index) = self.index(id)
        {
            self.nodes[index].folded = folded;
        }
    }

    pub fn fold_inactive(&mut self, panel: PanelId, active: TabId) {
        let parents: Vec<_> = self
            .rows(panel)
            .into_iter()
            .filter(|row| row.is_parent && !self.branch(row.id).contains(&active))
            .map(|row| row.id)
            .collect();
        for id in parents {
            self.set_folded(id, true);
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
        let previous = self.nodes[..index]
            .iter()
            .rev()
            .find(|item| same_siblings(item, node));
        let end = self.branch_end_index(node.id);
        let (parent, before) = match movement {
            TreeMove::Up => (node.parent, Some(previous?.id)),
            TreeMove::Down
                if self
                    .nodes
                    .get(end)
                    .is_some_and(|next| same_siblings(next, node)) =>
            {
                (
                    node.parent,
                    self.sibling_at(self.branch_end_index(self.nodes[end].id), index),
                )
            }
            TreeMove::Down | TreeMove::Outdent => self.outdent_destination(node.parent?)?,
            TreeMove::Indent => (Some(previous?.id), None),
            TreeMove::Start => (
                None,
                self.sibling_at(self.panel_start(panel), index).or_else(|| {
                    self.nodes
                        .get(self.panel_start(panel))
                        .filter(|first| first.panel == panel)
                        .map(|first| first.id)
                }),
            ),
            TreeMove::End => (None, None),
        };
        Some(Drop {
            panel,
            parent,
            before,
        })
    }

    fn sibling_at(&self, candidate: usize, index: usize) -> Option<TabId> {
        let node = self.nodes.get(candidate)?;
        same_siblings(node, &self.nodes[index]).then_some(node.id)
    }

    fn outdent_destination(&self, parent: TabId) -> Option<(Option<TabId>, Option<TabId>)> {
        let index = self.index(parent)?;
        let before = self.sibling_at(self.branch_end_index(parent), index);
        Some((self.nodes[index].parent, before))
    }

    fn reposition_pinned(&mut self, index: usize, movement: TreeMove) -> bool {
        let count = self.nodes.iter().take_while(|node| node.pinned).count();
        let target = match movement {
            TreeMove::Up => index.checked_sub(1),
            TreeMove::Down if index + 1 < count => Some(index + 1),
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

    pub fn sort_panel_by<K: Ord>(&mut self, panel: PanelId, mut key: impl FnMut(TabId) -> K) {
        let mut parents = vec![None];
        parents.extend(
            self.ordered_unpinned(Some(panel), false)
                .into_iter()
                .map(Some),
        );
        for parent in parents {
            self.sort_siblings(panel, parent, &mut key);
        }
    }

    fn sort_siblings<K: Ord>(
        &mut self,
        panel: PanelId,
        parent: Option<TabId>,
        key: &mut impl FnMut(TabId) -> K,
    ) {
        let mut siblings: Vec<_> = self
            .nodes
            .iter()
            .filter(|node| !node.pinned && node.panel == panel && node.parent == parent)
            .map(|node| node.id)
            .collect();
        siblings.sort_by_cached_key(|&id| key(id));
        let mut before = None;
        for id in siblings.into_iter().rev() {
            self.move_branch(
                id,
                Drop {
                    panel,
                    parent,
                    before,
                },
            );
            before = Some(id);
        }
    }
}

fn same_siblings(left: &super::Node, right: &super::Node) -> bool {
    !left.pinned && left.panel == right.panel && left.parent == right.parent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::Placement;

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
    fn panel_sort_keeps_branches_and_fold_inactive_preserves_active_ancestors() {
        let mut tree = TabTree::new();
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(4, 0, Placement::LastChildOf(2));
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(1));
        tree.sort_panel_by(0, |id| id);
        tree.fold_inactive(0, 4);
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 2, 4]);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 3, 2, 4]);
        tree.reveal(3);
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 3, 2, 4]);
    }
}
