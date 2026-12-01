//! Records and restores anchors around removed tree rows.

use std::collections::{HashMap, HashSet};

use super::{Drop, Node, PanelId, TabId, TabTree};

/// Position of a closed row relative to its original siblings.
#[derive(Clone, Copy)]
pub struct ClosedPosition {
    pub id: TabId,
    pub panel: PanelId,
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
            .filter(|node| self.is_sibling(node));
        let surviving_child = nodes[self.index + 1..self.branch_end]
            .iter()
            .find(|child| child.parent == Some(self.id) && !doomed.contains(&child.id));
        let before = surviving_child.or_else(|| next_siblings.clone().next());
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
    pub fn closed_position(&self, id: TabId, doomed: &HashSet<TabId>) -> ClosedPosition {
        let index = self.index(id).expect("close plan contains a live tab");
        let node = &self.nodes[index];
        let branch_end = self.branch_end_index(id);
        let mut position = ClosedPosition {
            id,
            panel: node.panel,
            depth: self.level(id),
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
            return self.branch_end_index(self.nodes[previous].id);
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
