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
        let branch_end = self.branch_end_at(start);
        let end = if self.closes_children_at(start, policy.children) {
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
            hidden: self.close_range_has_hidden_tabs(id, &removed),
            removed,
            branch_end,
            promote_first_child: policy.promote_first_child,
        })
    }

    pub(super) fn closes_children_at(&self, index: usize, children: CloseChildren) -> bool {
        !self.flat
            && match children {
                CloseChildren::All => true,
                CloseChildren::Folded => self.nodes[index].folded,
                CloseChildren::None => false,
            }
    }

    fn close_range_has_hidden_tabs(&self, root: TabId, removed: &Range<usize>) -> bool {
        // Any hidden descendant in a complete preorder branch either inherits a
        // fold above the root or follows a folded ancestor inside the branch.
        self.is_hidden(root)
            || self.nodes[removed.clone()]
                .windows(2)
                .any(|pair| pair[0].folded && pair[1].parent == Some(pair[0].id))
    }

    /// Apply a plan immediately, without intervening changes to the tree.
    pub fn remove(&mut self, plan: ClosePlan) -> Vec<TabId> {
        if plan.leaves_children() {
            self.outdent_children(&plan);
        }
        let parent = self.nodes[plan.removed.start].parent;
        self.nodes.drain(plan.removed);
        self.forget_closed_tabs(&plan.doomed);
        self.clear_empty_fold(parent);
        self.enforce_depth_limit();
        plan.doomed
    }

    fn forget_closed_tabs(&mut self, doomed: &[TabId]) {
        if let [id] = doomed {
            self.recent_tabs.retain(|recent| recent != id);
            return;
        }
        let closed: HashSet<_> = doomed.iter().copied().collect();
        self.recent_tabs.retain(|id| !closed.contains(id));
    }

    pub fn replace_parent(&mut self, id: TabId, replacement: TabId) {
        let Some(index) = self.index(id) else { return };
        let end = self.branch_end_at(index);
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
        loaded: impl Fn(TabId) -> bool,
        previous_panel_tab: Option<TabId>,
    ) -> Option<TabId> {
        let index = self.index(active)?;
        self.close_successor(
            &(index..index + 1),
            policy,
            |id| !doomed.contains(&id),
            loaded,
            previous_panel_tab,
        )
    }

    pub fn ordered_close_ids<'a>(
        &'a self,
        doomed: &'a HashSet<TabId>,
    ) -> impl Iterator<Item = TabId> + 'a {
        self.nodes
            .iter()
            .filter(move |node| doomed.contains(&node.id))
            .map(|node| node.id)
    }

    fn close_successor(
        &self,
        removed: &Range<usize>,
        policy: ClosePolicy,
        available: impl Fn(TabId) -> bool,
        loaded: impl Fn(TabId) -> bool,
        previous_panel_tab: Option<TabId>,
    ) -> Option<TabId> {
        if matches!(policy.successor, Successor::Native) {
            return self
                .adjacent(removed, false)
                .find(|(index, _)| available(self.nodes[*index].id))
                .map(|(index, _)| self.nodes[index].id);
        }
        let closing = &self.nodes[removed.start];
        if matches!(policy.successor, Successor::RecentlyActive) {
            let eligible = |id| available(id) && loaded(id);
            let history = self.recent_successor(removed, closing.panel, policy, eligible);
            if history.is_some() {
                return history;
            }
        }
        let previous_panel_tab = previous_panel_tab.filter(|&id| available(id) && loaded(id));
        let candidates = self.adjacent(removed, prefers_previous(policy));
        self.directional_successor(
            candidates.filter(|(index, _)| available(self.nodes[*index].id)),
            policy,
            closing,
            loaded,
            previous_panel_tab,
        )
    }

    fn recent_successor(
        &self,
        removed: &Range<usize>,
        panel: PanelId,
        policy: ClosePolicy,
        available: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        let mut indexed = None;
        let mut lookups = 0;
        const DIRECT_LOOKUPS: usize = 32;
        let candidates = self.recent_tabs.iter().rev().filter_map(|id| {
            if lookups < DIRECT_LOOKUPS {
                lookups += 1;
                return self.index(*id);
            }
            indexed
                .get_or_insert_with(|| {
                    self.nodes
                        .iter()
                        .enumerate()
                        .map(|(index, node)| (node.id, index))
                        .collect::<std::collections::HashMap<_, _>>()
                })
                .get(id)
                .copied()
        });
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
        candidates: impl Iterator<Item = (usize, bool)>,
        policy: ClosePolicy,
        closing: &Node,
        loaded: impl Fn(TabId) -> bool,
        previous_panel_tab: Option<TabId>,
    ) -> Option<TabId> {
        let branch = self.preferred_successor_branch(closing, policy);
        let candidates = self.classify_successor_candidates(candidates, policy, branch.as_ref());
        let visible = || {
            candidates
                .iter()
                .filter_map(|&(node, visible, same_branch)| visible.then_some((node, same_branch)))
        };
        let ready = || visible().filter(|(node, _)| loaded(node.id));
        let local = self.local_successor(ready(), closing, policy, branch.is_some());
        let local_fallback = || {
            self.local_successor(visible(), closing, policy, branch.is_some())
                .or_else(|| {
                    candidates
                        .iter()
                        .map(|&(node, _, _)| node)
                        .find(|node| node.panel == closing.panel)
                })
        };
        let successor = local
            .or_else(|| {
                if policy.stay_in_panel {
                    local_fallback()
                } else {
                    None
                }
            })
            .map(|node| node.id)
            .or(previous_panel_tab)
            .or_else(|| ready().next().map(|(node, _)| node.id))
            .or_else(|| visible().next().map(|(node, _)| node.id))
            .or_else(|| candidates.first().map(|(node, _, _)| node.id))?;
        let replaces_tab_with_pin = !closing.pinned && self.is_pinned(successor);
        if !replaces_tab_with_pin {
            return Some(successor);
        }
        // Only pins are loaded. Load an ordinary tab of this panel instead.
        let ordinary = visible()
            .map(|(node, _)| node)
            .find(|node| !node.pinned && node.panel == closing.panel);
        Some(ordinary.map_or(successor, |node| node.id))
    }

    /// Pairs each candidate node with whether it is visible to the policy and
    /// whether it lies in the preferred successor branch.
    fn classify_successor_candidates(
        &self,
        candidates: impl Iterator<Item = (usize, bool)>,
        policy: ClosePolicy,
        branch: Option<&Range<usize>>,
    ) -> Vec<(&Node, bool, bool)> {
        let hidden = self.hidden_tab_positions();
        candidates
            .map(|(index, backwards)| {
                let visible = (!backwards && policy.include_hidden) || !hidden[index];
                let same_branch = branch.is_some_and(|range| range.contains(&index));
                (&self.nodes[index], visible, same_branch)
            })
            .collect()
    }

    fn hidden_tab_positions(&self) -> Vec<bool> {
        let mut hidden = vec![false; self.nodes.len()];
        if self.flat {
            return hidden;
        }
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            let end = if node.folded {
                self.branch_end_at(index)
            } else {
                index + 1
            };
            hidden[index + 1..end].fill(true);
            index = end;
        }
        hidden
    }

    fn local_successor<'a>(
        &self,
        candidates: impl Iterator<Item = (&'a Node, bool)> + Clone,
        closing: &Node,
        policy: ClosePolicy,
        prefer_branch: bool,
    ) -> Option<&'a Node> {
        let branch = prefer_branch
            .then(|| candidates.clone().find(|(_, same_branch)| *same_branch))
            .flatten();
        branch
            .or_else(|| {
                candidates.clone().find(|(node, _)| {
                    node.pinned == closing.pinned
                        && (node.panel == closing.panel
                            || (closing.pinned && !policy.stay_in_panel))
                })
            })
            .or_else(|| {
                candidates
                    .into_iter()
                    .find(|(node, _)| node.panel == closing.panel)
            })
            .map(|(node, _)| node)
    }

    fn preferred_successor_branch(
        &self,
        closing: &Node,
        policy: ClosePolicy,
    ) -> Option<Range<usize>> {
        if self.flat || !matches!(policy.successor, Successor::Next) {
            return None;
        }
        let parent = self.index(closing.parent?)?;
        Some(parent..self.branch_end_at(parent))
    }

    fn adjacent(
        &self,
        removed: &Range<usize>,
        backwards: bool,
    ) -> impl Iterator<Item = (usize, bool)> {
        let after = (removed.end..self.nodes.len()).map(|index| (index, false));
        let before = || (0..removed.start).rev().map(|index| (index, true));
        backwards
            .then(before)
            .into_iter()
            .flatten()
            .chain(after)
            .chain((!backwards).then(before).into_iter().flatten())
    }

    fn selectable(&self, node: &Node, policy: ClosePolicy) -> bool {
        policy.include_hidden || !self.is_hidden(node.id)
    }
}

fn prefers_previous(policy: ClosePolicy) -> bool {
    matches!(policy.successor, Successor::Previous)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::Placement;

    #[test]
    fn closing_one_tab_never_asks_for_confirmation() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        let plan = tree.plan_close(1, ClosePolicy::default()).unwrap();
        assert!(!plan.requires_confirmation(CloseWarning::Any));
    }

    #[test]
    fn closing_a_pin_crosses_panels_only_without_stay_in_panel() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 1, Placement::PanelEnd);
        tree.insert(3, 0, Placement::PanelEnd);
        tree.set_pinned(1, true);
        tree.set_pinned(2, true);
        let doomed = HashSet::from([1]);
        let successor = |stay_in_panel| {
            let policy = ClosePolicy {
                stay_in_panel,
                ..ClosePolicy::default()
            };
            tree.close_successor_for(1, &doomed, policy, |_| true, None)
        };
        assert_eq!(successor(false), Some(2));
        assert_eq!(successor(true), Some(3));
    }

    #[test]
    fn closing_an_ordinary_tab_selects_a_pin_only_when_no_ordinary_tab_remains() {
        // Pins 1 (this panel) and 2 (another panel) are loaded; 4 and 5 are not.
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 1, Placement::PanelEnd);
        tree.set_pinned(1, true);
        tree.set_pinned(2, true);
        for id in [3, 4, 5] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let close = |closing, doomed: &[TabId], successor, stay_in_panel| {
            let policy = ClosePolicy {
                successor,
                stay_in_panel,
                ..ClosePolicy::default()
            };
            let doomed = doomed.iter().copied().collect();
            tree.close_successor_for(closing, &doomed, policy, |id| id < 4, None)
        };
        for successor in [Successor::Next, Successor::Previous] {
            for stay_in_panel in [false, true] {
                assert_eq!(close(3, &[3], successor, stay_in_panel), Some(4));
                assert_eq!(close(3, &[3, 4], successor, stay_in_panel), Some(5));
                assert_eq!(close(4, &[4], successor, stay_in_panel), Some(3));
                assert_eq!(close(3, &[3, 4, 5], successor, stay_in_panel), Some(1));
            }
        }
    }

    #[test]
    fn previous_panel_successor_must_survive_and_be_loaded() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 1, Placement::PanelEnd);
        tree.insert(3, 2, Placement::PanelEnd);
        let policy = ClosePolicy::default();
        let doomed = HashSet::from([1]);

        assert_eq!(
            tree.close_successor_for(1, &doomed, policy, |_| true, Some(3)),
            Some(3)
        );
        assert_eq!(
            tree.close_successor_for(1, &doomed, policy, |id| id != 3, Some(3)),
            Some(2)
        );
        let doomed = HashSet::from([1, 3]);
        assert_eq!(
            tree.close_successor_for(1, &doomed, policy, |_| true, Some(3)),
            Some(2)
        );
    }

    #[test]
    fn replacing_a_parent_forgets_only_the_replaced_tab_in_recent_history() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        for id in [3, 2, 1] {
            tree.activate(id, 0, crate::tabs::Expansion::default(), false);
        }
        tree.replace_parent(1, 9);
        assert_eq!(tree.recent_in_panel(0).collect::<Vec<_>>(), [2, 3]);
    }

    #[test]
    fn only_the_next_successor_prefers_the_closing_tabs_branch() {
        // A, P [C, D]: closing C with P unloaded.
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(2));
        let doomed = HashSet::from([3]);
        let successor = |successor| {
            let policy = ClosePolicy {
                successor,
                ..ClosePolicy::default()
            };
            tree.close_successor_for(3, &doomed, policy, |id| id != 2, None)
        };
        assert_eq!(successor(Successor::Previous), Some(1));
        assert_eq!(successor(Successor::Next), Some(4));
    }

    #[test]
    fn replacing_a_parent_keeps_grandchildren_under_their_own_parent() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.replace_parent(1, 9);
        assert_eq!((tree.parent(2), tree.parent(3)), (Some(9), Some(2)));
    }

    #[test]
    fn without_a_loaded_successor_a_visible_tab_wins_over_a_hidden_one() {
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(1, 0, Placement::LastChildOf(10));
        tree.insert(2, 0, Placement::LastChildOf(10));
        tree.fold(10);
        let doomed = HashSet::from([1]);
        let policy = ClosePolicy::default();
        assert_eq!(
            tree.close_successor_for(1, &doomed, policy, |_| false, None),
            Some(10)
        );
    }
}
