//! Records and restores anchors around removed tree rows.

use std::collections::HashMap;

use super::{ClosePlan, Drop, Node, PanelId, TabId, TabTree};

/// Position of a closed row relative to its original siblings.
#[derive(Clone, Copy)]
pub struct ClosedPosition {
    pub id: TabId,
    pub panel: PanelId,
    pub depth: usize,
    parent: Option<TabId>,
    before: Option<TabId>,
    after: Option<TabId>,
    pinned: bool,
    folded: bool,
}

impl ClosedPosition {
    pub fn remap_anchors(&mut self, ids: &HashMap<TabId, TabId>) {
        self.parent = self.parent.map(|id| ids.get(&id).copied().unwrap_or(id));
        self.before = self.before.map(|id| ids.get(&id).copied().unwrap_or(id));
        self.after = self.after.map(|id| ids.get(&id).copied().unwrap_or(id));
    }

    fn is_sibling(&self, node: &Node) -> bool {
        node.pinned == self.pinned
            && (self.pinned || (node.parent == self.parent && node.panel == self.panel))
    }
}

impl TabTree {
    pub fn closed_position(&self, id: TabId, plan: &ClosePlan) -> ClosedPosition {
        let index = self.index(id).expect("close plan contains a live tab");
        let node = &self.nodes[index];
        let mut position = ClosedPosition {
            id,
            panel: node.panel,
            depth: self.level(id),
            parent: node.parent,
            pinned: node.pinned,
            folded: node.folded,
            before: None,
            after: None,
        };
        let branch_end = self.branch_end_index(id);
        let surviving_child = self.nodes[plan.removed.end..plan.branch_end]
            .iter()
            .find(|child| child.parent == Some(id));
        position.before = surviving_child
            .or_else(|| {
                self.nodes[branch_end..]
                    .iter()
                    .find(|other| position.is_sibling(other))
            })
            .map(|other| other.id);
        position.after = self.nodes[..index]
            .iter()
            .rev()
            .find(|other| position.is_sibling(other))
            .map(|other| other.id);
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
        let index = self.index(id).expect("restored tab exists");
        self.nodes[index].folded = position.folded;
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
