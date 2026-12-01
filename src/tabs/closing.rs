use std::collections::HashSet;
use std::ops::Range;

use super::{Node, PanelId, TabId, TabTree};

#[derive(Clone, Copy, Default)]
pub enum CloseChildren {
    All,
    #[default]
    Folded,
    None,
}

#[derive(Clone, Copy, Default)]
pub enum Successor {
    #[default]
    Next,
    Previous,
    RecentlyActive,
    Native,
}

#[derive(Clone, Copy, Default)]
pub struct ClosePolicy {
    pub children: CloseChildren,
    pub promote_first_child: bool,
    pub successor: Successor,
    pub stay_in_panel: bool,
    pub global_history: bool,
    pub include_hidden: bool,
}

#[derive(Clone, Copy)]
pub enum CloseWarning {
    Any,
    Hidden,
    None,
}

/// A close decision for the tree in its current state.
#[derive(Debug)]
pub struct ClosePlan {
    pub doomed: Vec<TabId>,
    pub successor: Option<TabId>,
    hidden: bool,
    removed: Range<usize>,
    branch_end: usize,
    promote_first_child: bool,
}

impl ClosePlan {
    pub fn requires_confirmation(&self, warning: CloseWarning) -> bool {
        self.doomed.len() > 1
            && match warning {
                CloseWarning::Any => true,
                CloseWarning::Hidden => self.hidden,
                CloseWarning::None => false,
            }
    }

    pub fn leaves_children(&self) -> bool {
        self.removed.end < self.branch_end
    }
}

impl TabTree {
    pub fn plan_close(&self, id: TabId, policy: ClosePolicy) -> Option<ClosePlan> {
        let start = self.index(id)?;
        let branch_end = self.branch_end_index(id);
        let remove_children = !self.flat
            && match policy.children {
                CloseChildren::All => true,
                CloseChildren::Folded => self.is_folded(id),
                CloseChildren::None => false,
            };
        let end = if remove_children {
            branch_end
        } else {
            start + 1
        };
        let removed = start..end;
        Some(ClosePlan {
            doomed: self.nodes[removed.clone()]
                .iter()
                .map(|node| node.id)
                .collect(),
            successor: self.close_successor(&removed, policy, |_| true),
            hidden: self.nodes[removed.clone()]
                .iter()
                .any(|node| self.is_hidden(node.id)),
            removed,
            branch_end,
            promote_first_child: policy.promote_first_child,
        })
    }

    /// Apply a plan immediately, without intervening changes to the tree.
    pub fn remove(&mut self, plan: ClosePlan) -> Vec<TabId> {
        if plan.leaves_children() {
            self.outdent_children(&plan);
        }
        let parent = self.nodes[plan.removed.start].parent;
        self.nodes.drain(plan.removed);
        self.recent_tabs.retain(|id| !plan.doomed.contains(id));
        self.clear_empty_fold(parent);
        self.enforce_depth_limit();
        plan.doomed
    }

    pub fn replace_parent(&mut self, id: TabId, replacement: TabId) {
        let Some(index) = self.index(id) else { return };
        let end = self.branch_end_index(id);
        self.nodes[index].id = replacement;
        self.recent_tabs.retain(|recent| *recent != id);
        for child in &mut self.nodes[index + 1..end] {
            if child.parent == Some(id) {
                child.parent = Some(replacement);
            }
        }
    }

    fn outdent_children(&mut self, plan: &ClosePlan) {
        let index = plan.removed.start;
        let end = plan.branch_end;
        if !plan.promote_first_child {
            self.reparent_direct_children(index, end);
            return;
        }
        let removed = self.nodes[index].id;
        let first = self.nodes[index + 1].id;
        self.nodes[index + 1].parent = self.nodes[index].parent;
        for child in &mut self.nodes[index + 2..end] {
            if child.parent == Some(removed) {
                child.parent = Some(first);
            }
        }
    }

    pub fn close_successor_for(
        &self,
        active: TabId,
        doomed: &HashSet<TabId>,
        policy: ClosePolicy,
        eligible: impl Fn(TabId) -> bool + Copy,
    ) -> Option<TabId> {
        let index = self.index(active)?;
        self.close_successor(&(index..index + 1), policy, |id| {
            !doomed.contains(&id) && eligible(id)
        })
    }

    pub fn ordered_close_ids(&self, doomed: &HashSet<TabId>) -> Vec<TabId> {
        self.nodes
            .iter()
            .filter(|node| doomed.contains(&node.id))
            .map(|node| node.id)
            .collect()
    }

    fn close_successor(
        &self,
        removed: &Range<usize>,
        policy: ClosePolicy,
        available: impl Fn(TabId) -> bool + Copy,
    ) -> Option<TabId> {
        if matches!(policy.successor, Successor::Native) {
            return self
                .adjacent(removed, false)
                .find(|node| available(node.id))
                .map(|node| node.id);
        }
        let closing = &self.nodes[removed.start];
        if matches!(policy.successor, Successor::RecentlyActive) {
            let history = self.recent_successor(removed, closing.panel, policy, available);
            if history.is_some() {
                return history;
            }
        }
        self.directional_successor(removed, policy, closing, available)
    }

    fn recent_successor(
        &self,
        removed: &Range<usize>,
        panel: PanelId,
        policy: ClosePolicy,
        available: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        let candidates = self
            .recent_tabs
            .iter()
            .rev()
            .filter_map(|id| self.index(*id));
        let global = policy.global_history && !policy.stay_in_panel;
        candidates
            .filter(|index| !removed.contains(index))
            .map(|index| &self.nodes[index])
            .filter(|node| global || node.panel == panel)
            .find(|node| available(node.id) && self.selectable(node, policy))
            .map(|node| node.id)
    }

    fn directional_successor(
        &self,
        removed: &Range<usize>,
        policy: ClosePolicy,
        closing: &Node,
        available: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        let backwards = matches!(policy.successor, Successor::Previous);
        let candidates = || {
            self.adjacent(removed, backwards)
                .filter(|node| available(node.id))
        };
        let eligible = || candidates().filter(|node| self.selectable(node, policy));
        let branch = self.branch_successor(eligible(), closing, policy);
        let same_kind = eligible().find(|node| {
            node.pinned == closing.pinned
                && (node.panel == closing.panel || (closing.pinned && !policy.stay_in_panel))
        });
        let same_panel = || eligible().find(|node| node.panel == closing.panel);
        let hidden_in_panel = || candidates().find(|node| node.panel == closing.panel);
        branch
            .or(same_kind)
            .or_else(same_panel)
            .or_else(|| policy.stay_in_panel.then(hidden_in_panel).flatten())
            .or_else(|| eligible().next())
            .or_else(|| candidates().next())
            .map(|node| node.id)
    }

    fn branch_successor<'a>(
        &'a self,
        mut candidates: impl Iterator<Item = &'a Node>,
        closing: &Node,
        policy: ClosePolicy,
    ) -> Option<&'a Node> {
        let parent = closing.parent?;
        if !matches!(policy.successor, Successor::Next) {
            return None;
        }
        candidates.find(|node| {
            node.id == parent || self.ancestors(node.id).any(|ancestor| ancestor == parent)
        })
    }

    fn adjacent(&self, removed: &Range<usize>, backwards: bool) -> impl Iterator<Item = &Node> {
        let after = &self.nodes[removed.end..];
        let before = &self.nodes[..removed.start];
        let before_first = backwards.then(|| before.iter().rev());
        let before_last = (!backwards).then(|| before.iter().rev());
        before_first
            .into_iter()
            .flatten()
            .chain(after)
            .chain(before_last.into_iter().flatten())
    }

    fn selectable(&self, node: &Node, policy: ClosePolicy) -> bool {
        policy.include_hidden || !self.is_hidden(node.id)
    }
}
