use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use super::{ClosePolicy, Drop, Node, PanelId, TabId, TabSelection, TabTree};

#[derive(Clone, Copy)]
pub struct TabPosition {
    pub panel: PanelId,
    parent: Option<TabId>,
    pinned: bool,
    index: usize,
}

impl TabPosition {
    pub fn after(self) -> Self {
        Self {
            index: self.index + 1,
            ..self
        }
    }
}

impl TabSelection {
    pub fn menu_targets(&self, tree: &TabTree, clicked: TabId) -> Vec<TabId> {
        if !self.contains(clicked) {
            return vec![clicked];
        }
        let Some(index) = tree.index(clicked) else {
            return Vec::new();
        };
        let target = &tree.nodes[index];
        if target.pinned {
            return tree
                .nodes
                .iter()
                .take_while(|node| node.pinned)
                .filter(|node| self.contains(node.id))
                .map(|node| node.id)
                .collect();
        }
        tree.iter_panel_tab_ids(target.panel, false)
            .filter(|&id| self.contains(id))
            .collect()
    }

    /// The earliest selected target, else the first target.
    pub fn first_menu_target(&self, targets: &[TabId]) -> Option<TabId> {
        targets
            .iter()
            .copied()
            .min_by_key(|id| self.selected.get_index_of(id).unwrap_or(usize::MAX))
    }

    pub fn in_selection_order(&self) -> impl Iterator<Item = TabId> + '_ {
        self.selected.iter().copied()
    }

    #[cfg(any(test, feature = "panels"))]
    pub fn select_panel(&mut self, tree: &TabTree, panel: PanelId) {
        self.replace_selection(tree.iter_panel_tab_ids(panel, false));
    }

    pub fn select_ids(&mut self, ids: Vec<TabId>) {
        self.replace_selection(ids.into_iter());
    }

    fn replace_selection(&mut self, ids: impl Iterator<Item = TabId>) {
        self.selected.clear();
        self.selected.extend(ids);
        self.anchor = self.selected.first().copied();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabNavigation {
    Next,
    Previous,
    Number(usize),
    Last,
}

fn next_navigation_target(
    mut candidates: impl Iterator<Item = TabId>,
    active: TabId,
) -> Option<TabId> {
    let first = candidates.next()?;
    if first == active || candidates.any(|id| id == active) {
        candidates.next().or(Some(first))
    } else {
        Some(first)
    }
}

fn previous_navigation_target(
    mut candidates: impl Iterator<Item = TabId>,
    active: TabId,
) -> Option<TabId> {
    let first = candidates.next()?;
    if first == active {
        return candidates.last().or(Some(first));
    }
    let mut previous = first;
    for id in candidates {
        if id == active {
            break;
        }
        previous = id;
    }
    Some(previous)
}

type Siblings = (bool, Option<PanelId>, Option<TabId>);

impl TabTree {
    /// The tab to activate when switching to `panel`: the panel's last active
    /// tab if it is still a regular tab there and eligible, else the first
    /// eligible regular tab.
    pub fn resume_tab(
        &self,
        panel: PanelId,
        last: Option<TabId>,
        eligible: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        last.filter(|&id| self.panel(id) == Some(panel) && !self.is_pinned(id) && eligible(id))
            .or_else(|| {
                self.iter_panel_tab_ids(panel, false)
                    .find(|&id| eligible(id))
            })
    }

    pub fn panel_tab_ids(&self, panel: PanelId, include_pinned: bool) -> Vec<TabId> {
        self.iter_panel_tab_ids(panel, include_pinned).collect()
    }

    pub fn iter_panel_tab_ids(
        &self,
        panel: PanelId,
        include_pinned: bool,
    ) -> impl Iterator<Item = TabId> + '_ {
        self.nodes
            .iter()
            .filter(move |node| node.panel == panel && (include_pinned || !node.pinned))
            .map(|node| node.id)
    }

    #[cfg(any(test, feature = "panels"))]
    pub fn collapse_inactive(&mut self, panel: PanelId, active: TabId) {
        let parents: HashSet<_> = self.nodes.iter().filter_map(|node| node.parent).collect();
        let active_branch = self.root_of(active);
        let roots = self
            .nodes
            .iter_mut()
            .filter(|node| node.panel == panel && node.parent.is_none());
        for node in roots {
            if node.id != active_branch && parents.contains(&node.id) {
                node.folded = true;
            }
        }
    }

    #[cfg(any(test, feature = "panels"))]
    pub fn expand_panel(&mut self, panel: PanelId) {
        for node in self.nodes.iter_mut().filter(|node| node.panel == panel) {
            node.folded = false;
        }
    }

    #[cfg(any(test, feature = "panels"))]
    pub fn transfer_panel_tabs(&mut self, from: PanelId, to: PanelId) {
        let moves = |node: &Node| !node.pinned && node.panel == from;
        let destination = self.transfer_destination_end(from, to);
        let insert_at = self.nodes[..destination]
            .iter()
            .filter(|node| !moves(node))
            .count();
        let moved: Vec<_> = self
            .nodes
            .extract_if(.., |node| moves(node))
            .map(|mut node| {
                node.panel = to;
                node
            })
            .collect();
        if !moved.is_empty() {
            // Pins have no children, so the moved block keeps every tab's depth.
            self.nodes.splice(insert_at..insert_at, moved);
        }
        for pinned in self
            .nodes
            .iter_mut()
            .take_while(|node| node.pinned)
            .filter(|node| node.panel == from)
        {
            pinned.panel = to;
        }
    }

    #[cfg(any(test, feature = "panels"))]
    fn transfer_destination_end(&self, from: PanelId, to: PanelId) -> usize {
        if from == to {
            let roots = self
                .nodes
                .iter()
                .filter(|node| !node.pinned && node.panel == from && node.parent.is_none());
            // Moving the only branch within its panel leaves an empty destination.
            if roots.take(2).count() < 2 {
                return self.nodes.len();
            }
        }
        self.panel_end(to)
    }

    #[cfg(any(test, feature = "panels"))]
    fn root_of(&self, id: TabId) -> TabId {
        let mut root = id;
        while let Some(parent) = self.parent(root) {
            root = parent;
        }
        root
    }

    pub fn navigate(
        &self,
        panel: PanelId,
        active: TabId,
        navigation: TabNavigation,
        visible: Vec<TabId>,
    ) -> Option<TabId> {
        let rows = self.iter_visible_panel_ids(panel);
        let mut candidates = visible.into_iter().chain(rows);
        match navigation {
            TabNavigation::Number(number) => candidates.nth(number.checked_sub(1)?),
            TabNavigation::Last => candidates.last(),
            TabNavigation::Next => next_navigation_target(candidates, active),
            TabNavigation::Previous => previous_navigation_target(candidates, active),
        }
    }

    pub fn position(&self, id: TabId) -> Option<TabPosition> {
        let index = self.index(id)?;
        let node = &self.nodes[index];
        let key = sibling_key(node, false);
        let siblings_before = self.nodes[..index]
            .iter()
            .filter(|other| sibling_key(other, false) == key);
        Some(TabPosition {
            panel: node.panel,
            parent: node.parent,
            pinned: node.pinned,
            index: siblings_before.count(),
        })
    }

    pub fn shortcut_group_position(&self, first: TabId) -> Option<TabPosition> {
        let position = self.position(first)?;
        let allowed = self.flat
            || self
                .depth_limit
                .is_none_or(|limit| self.level(first) < limit);
        if !allowed {
            return None;
        }
        if position.pinned {
            return Some(TabPosition {
                pinned: false,
                index: 0,
                ..position
            });
        }
        Some(position)
    }

    /// Places a newly inserted tab at its saved sibling position.
    pub fn place_tab(&mut self, id: TabId, position: TabPosition) {
        if position.pinned {
            self.set_pinned(id, true);
            let Some(index) = self.index(id) else { return };
            let tab = self.nodes.remove(index);
            self.nodes.insert(position.index.min(index), tab);
            return;
        }
        let panel = position.panel;
        let parent = position
            .parent
            .filter(|parent| self.eligible_opener(*parent, panel).is_some());
        let before = self
            .nodes
            .iter()
            .filter(|node| {
                !node.pinned && node.id != id && node.panel == panel && node.parent == parent
            })
            .nth(position.index)
            .map(|node| node.id);
        self.move_branch(
            id,
            Drop {
                panel,
                parent,
                before,
            },
        );
    }

    /// Finds the next eligible visible tab, then the previous one, before leaving the current scope.
    pub fn successor(
        &self,
        active: TabId,
        shown: PanelId,
        eligible: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        let mut scope = self.selection_scope(active);
        let mut previous = Vec::new();
        for id in scope.by_ref() {
            if id == active {
                return scope
                    .chain(previous.into_iter().rev())
                    .find(|&id| eligible(id))
                    .or_else(|| self.successor_outside_scope(active, shown, eligible));
            }
            previous.push(id);
        }
        self.successor_outside_scope(active, shown, eligible)
    }

    fn successor_outside_scope(
        &self,
        active: TabId,
        shown: PanelId,
        eligible: impl Fn(TabId) -> bool,
    ) -> Option<TabId> {
        let shown_rows = self.iter_visible_panel_ids(shown);
        let pins = self
            .nodes
            .iter()
            .take_while(|node| node.pinned)
            .map(|node| node.id);
        let visible = self
            .iter_visible_nodes(true)
            .filter(|(_, node)| !node.pinned)
            .map(|(_, node)| node.id);
        shown_rows
            .chain(pins)
            .chain(visible)
            .find(|&id| id != active && eligible(id))
    }

    pub fn close_targets(
        &self,
        ids: &[TabId],
        policy: ClosePolicy,
    ) -> (Vec<TabId>, HashSet<TabId>) {
        let positions: HashMap<_, _> = match ids {
            [] => return (Vec::new(), HashSet::new()),
            [id] => self
                .index(*id)
                .map(|index| (*id, index))
                .into_iter()
                .collect(),
            _ => self
                .nodes
                .iter()
                .enumerate()
                .map(|(index, node)| (node.id, index))
                .collect(),
        };
        let mut doomed = HashSet::new();
        let mut roots = Vec::new();
        for &id in ids {
            let Some(&start) = positions.get(&id).filter(|_| !doomed.contains(&id)) else {
                continue;
            };
            let end = if self.closes_children_at(start, policy.children) {
                self.branch_end_at(start)
            } else {
                start + 1
            };
            doomed.extend(self.nodes[start..end].iter().map(|node| node.id));
            roots.push(id);
        }
        (roots, doomed)
    }

    /// Moves selected roots in display order unless the target is in the dragged set.
    pub fn move_branch_set(&mut self, roots: &[TabId], target: Drop) {
        let carried: HashSet<_> = roots.iter().flat_map(|&id| self.branch(id)).collect();
        let valid = target
            .parent
            .into_iter()
            .chain(target.before)
            .all(|id| !carried.contains(&id));
        if !valid {
            return;
        }
        for &id in roots {
            self.move_branch(id, target);
        }
    }

    /// Returns selected branches, omitting any tab already carried by a selected ancestor.
    pub fn branch_roots(&self, ids: &[TabId]) -> Vec<TabId> {
        let mut selected: HashSet<_> = ids.iter().copied().collect();
        if selected.len() <= 1 {
            return ids.to_vec();
        }
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            if !selected.contains(&node.id) {
                index += 1;
                continue;
            }
            let end = self.branch_end_at(index);
            for descendant in &self.nodes[index + 1..end] {
                selected.remove(&descendant.id);
            }
            index = end;
        }
        ids.iter()
            .copied()
            .filter(|id| selected.contains(id))
            .collect()
    }

    pub fn children(&self, id: TabId) -> impl Iterator<Item = TabId> + '_ {
        self.nodes
            .iter()
            .filter(move |node| node.parent == Some(id))
            .map(|node| node.id)
    }

    pub fn can_flatten(&self, ids: &[TabId]) -> bool {
        let Some(&first) = ids.first() else {
            return false;
        };
        if self.is_pinned(first) {
            return false;
        }
        if ids.len() == 1 {
            return self.is_parent(first) || self.parent(first).is_some();
        }
        ids.iter().any(|&id| self.level(id) != self.level(first))
    }

    pub fn flatten_command_tabs(&mut self, ids: &[TabId]) {
        if self.flat {
            return;
        }
        let roots = self.command_flatten_roots(ids);
        let Some(shallowest) = roots
            .iter()
            .copied()
            .filter(|&id| !self.is_pinned(id))
            .min_by_key(|&id| self.level(id))
        else {
            return;
        };
        let parent = self.parent(shallowest);
        let panel = self.panel(shallowest);
        let flattened: HashSet<_> = roots
            .into_iter()
            .filter(|&id| !self.is_pinned(id) && self.panel(id) == panel)
            .flat_map(|id| self.branch(id))
            .collect();
        for node in self
            .nodes
            .iter_mut()
            .filter(|node| flattened.contains(&node.id))
        {
            node.parent = parent;
        }
        self.nodes = preorder_nodes(&self.nodes, &HashMap::new());
        // Flattened tabs are leaves now; this also unfolds parents that lost every child.
        let emptied: Vec<_> = self.folded_parents().collect();
        for id in emptied {
            self.clear_empty_fold(Some(id));
        }
    }

    fn command_flatten_roots(&self, ids: &[TabId]) -> Vec<TabId> {
        if let [id] = ids
            && !self.is_parent(*id)
        {
            return vec![self.parent(*id).unwrap_or(*id)];
        }
        self.branch_roots(ids)
    }

    pub fn flatten(&mut self, ids: &[TabId]) {
        let mut roots = self.branch_roots(ids);
        if let [id] = roots.as_mut_slice()
            && !self.is_parent(*id)
            && let Some(parent) = self.parent(*id)
        {
            *id = parent;
        }
        for id in roots {
            self.flatten_branch(id);
        }
    }

    fn flatten_branch(&mut self, id: TabId) {
        let Some(start) = self.index(id) else { return };
        let end = self.branch_end_at(start);
        let parent = self.nodes[start].parent;
        for node in &mut self.nodes[start..end] {
            node.parent = parent;
            node.folded = false;
        }
    }

    /// Sorts each sibling set together at its first selected position, carrying subtrees.
    pub fn sort_branches(
        &mut self,
        ids: &[TabId],
        panel_pins: bool,
        compare: impl Fn(TabId, TabId) -> Ordering,
    ) {
        let visible = self.visible_sort_ids(ids);
        let peers = match visible.as_slice() {
            [id] => self
                .index(*id)
                .map(|index| sibling_key(&self.nodes[index], panel_pins)),
            _ => None,
        };
        let selected = visible.into_iter().collect();
        self.apply_branch_sort(&selected, peers, panel_pins, compare);
    }

    fn visible_sort_ids(&self, ids: &[TabId]) -> Vec<TabId> {
        if self.flat {
            return ids.to_vec();
        }
        if ids.len() <= 1 {
            return ids
                .iter()
                .copied()
                .filter(|id| !self.is_hidden(*id))
                .collect();
        }
        let mut hidden = HashSet::new();
        let mut hidden_end = 0;
        for (index, node) in self.nodes.iter().enumerate() {
            if index < hidden_end {
                hidden.insert(node.id);
            } else if node.folded {
                hidden_end = self.branch_end_at(index);
            }
        }
        ids.iter()
            .copied()
            .filter(|id| !hidden.contains(id))
            .collect()
    }

    /// Sorts only the chosen branches and all of their descendants, including folded rows.
    pub fn sort_subtrees(&mut self, ids: &[TabId], compare: impl Fn(TabId, TabId) -> Ordering) {
        let mut included: HashSet<_> = ids.iter().copied().collect();
        // Parents precede descendants in display order, including folded branches.
        for node in &self.nodes {
            if node.parent.is_some_and(|parent| included.contains(&parent)) {
                included.insert(node.id);
            }
        }
        self.apply_branch_sort(&included, None, false, compare);
    }

    fn apply_branch_sort(
        &mut self,
        selected: &HashSet<TabId>,
        peers: Option<Siblings>,
        panel_pins: bool,
        compare: impl Fn(TabId, TabId) -> Ordering,
    ) {
        let mut order = HashMap::new();
        for mut siblings in self.sort_slots(selected, peers, panel_pins).into_values() {
            if siblings.len() < 2 {
                continue;
            }
            let first = siblings[0];
            order.extend(siblings[1..].iter().map(|&slot| (slot, Vec::new())));
            siblings.sort_by(|&left, &right| compare(self.nodes[left].id, self.nodes[right].id));
            order.insert(first, siblings);
        }
        if !order.is_empty() {
            self.nodes = preorder_nodes(&self.nodes, &order);
        }
    }

    fn sort_slots(
        &self,
        selected: &HashSet<TabId>,
        peers: Option<Siblings>,
        panel_pins: bool,
    ) -> HashMap<Siblings, Vec<usize>> {
        let mut slots: HashMap<Siblings, Vec<usize>> = HashMap::new();
        for (index, node) in self.nodes.iter().enumerate() {
            let key = sibling_key(node, panel_pins);
            if peers == Some(key) || selected.contains(&node.id) {
                slots.entry(key).or_default().push(index);
            }
        }
        slots
    }
}

pub(super) fn preorder_nodes(nodes: &[Node], order: &HashMap<usize, Vec<usize>>) -> Vec<Node> {
    let groups = nodes_by_parent(nodes);
    let mut result = Vec::with_capacity(nodes.len());
    let mut pending: Vec<_> = sorted_slots(&groups[&None], order).rev().collect();
    while let Some(index) = pending.pop() {
        let node = &nodes[index];
        result.push(node.clone());
        if let Some(children) = groups.get(&Some(node.id)) {
            pending.extend(sorted_slots(children, order).rev());
        }
    }
    result
}

fn nodes_by_parent(nodes: &[Node]) -> HashMap<Option<TabId>, Vec<usize>> {
    let mut groups: HashMap<Option<TabId>, Vec<usize>> = HashMap::new();
    groups.insert(None, Vec::new());
    for (index, node) in nodes.iter().enumerate() {
        groups.entry(node.parent).or_default().push(index);
    }
    groups
}

fn sorted_slots<'a>(
    slots: &'a [usize],
    order: &'a HashMap<usize, Vec<usize>>,
) -> impl DoubleEndedIterator<Item = usize> + 'a {
    slots.iter().flat_map(|slot| {
        order
            .get(slot)
            .map_or_else(|| std::slice::from_ref(slot), Vec::as_slice)
            .iter()
            .copied()
    })
}

fn sibling_key(node: &Node, panel_pins: bool) -> Siblings {
    let scoped = !node.pinned || panel_pins;
    (node.pinned, scoped.then_some(node.panel), node.parent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::Placement;

    #[test]
    fn panel_switch_resumes_the_last_regular_eligible_tab_or_the_first_eligible() {
        let mut tree = TabTree::new();
        for (id, panel) in [(1, 0), (2, 0), (3, 0), (4, 1)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        tree.set_pinned(1, true);
        let any = |_| true;
        assert_eq!(tree.resume_tab(0, Some(3), any), Some(3));
        assert_eq!(tree.resume_tab(0, Some(1), any), Some(2));
        assert_eq!(tree.resume_tab(0, Some(4), any), Some(2));
        assert_eq!(tree.resume_tab(0, None, any), Some(2));
        assert_eq!(tree.resume_tab(0, Some(3), |id| id != 3), Some(2));
        assert_eq!(tree.resume_tab(0, Some(2), |id| id == 3), Some(3));
        assert_eq!(tree.resume_tab(0, Some(2), |_| false), None);
    }

    #[test]
    fn navigation_wraps_and_uses_first_occurrence_including_duplicate_prefix_ids() {
        use TabNavigation::*;
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        tree.fold(1);
        let prefix = vec![3, 9, 3];
        for (active, navigation, expected) in [
            (3, Next, Some(9)),
            (3, Previous, Some(3)),
            (9, Previous, Some(3)),
            (1, Previous, Some(3)),
            (1, Next, Some(3)),
            (99, Next, Some(3)),
            (99, Previous, Some(3)),
            (99, Number(4), Some(1)),
            (99, Number(0), None),
            (99, Number(6), None),
            (99, Last, Some(3)),
        ] {
            assert_eq!(
                tree.navigate(0, active, navigation, prefix.clone()),
                expected
            );
        }
        assert_eq!(tree.navigate(1, 99, Next, Vec::new()), None);
        tree.set_flat(true);
        assert_eq!(tree.navigate(0, 1, Next, Vec::new()), Some(2));
        assert_eq!(tree.navigate(0, 3, Next, Vec::new()), Some(1));
    }

    #[test]
    fn navigation_with_one_candidate_stays_on_it() {
        use TabNavigation::*;
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        assert_eq!(tree.navigate(0, 1, Next, Vec::new()), Some(1));
        assert_eq!(tree.navigate(0, 1, Previous, Vec::new()), Some(1));
    }

    #[test]
    fn place_tab_uses_the_saved_sibling_slot_and_drops_an_ineligible_parent() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(2));
        // The new tab itself is not counted when it already precedes its slot.
        let after_first_root = tree.position(1).unwrap().after();
        tree.insert(10, 0, Placement::PanelStart);
        tree.place_tab(10, after_first_root);
        assert_eq!(tree.panel_tab_ids(0, false), [1, 10, 2, 3]);
        let after_child = tree.position(3).unwrap().after();
        tree.set_pinned(2, true);
        tree.insert(11, 0, Placement::PanelEnd);
        tree.place_tab(11, after_child);
        assert_eq!(tree.parent_tab(11), None);
        assert_eq!(tree.panel_tab_ids(0, false), [1, 11, 10, 3]);
    }

    #[test]
    fn place_tab_keeps_a_pinned_slot_inside_the_pins() {
        let mut tree = TabTree::new();
        for id in 1..=4 {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.set_pinned(1, true);
        tree.set_pinned(2, true);
        let after_first_pin = tree.position(1).unwrap().after();
        tree.insert(5, 0, Placement::PanelEnd);
        tree.place_tab(5, after_first_pin);
        assert_eq!(tree.panel_tab_ids(0, true), [1, 5, 2, 3, 4]);
        let past_the_pins = after_first_pin.after().after().after().after();
        tree.insert(6, 0, Placement::PanelEnd);
        tree.place_tab(6, past_the_pins);
        assert_eq!(tree.panel_tab_ids(0, true), [1, 5, 2, 6, 3, 4]);
    }

    #[test]
    fn shortcut_group_position_respects_the_depth_limit_and_unpins_the_slot() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::PanelEnd);
        tree.insert(5, 0, Placement::PanelEnd);
        tree.set_pinned(5, true);
        tree.set_pinned(4, true);
        tree.set_depth_limit(Some(2));
        assert_eq!(tree.parent_tab(3), Some(2));
        let group = tree.shortcut_group_position(2).unwrap();
        assert_eq!(
            (group.parent, group.pinned, group.index),
            (Some(1), false, 0)
        );
        // A group would put the deepest tab past the limit.
        assert!(tree.shortcut_group_position(3).is_none());
        // The second pin starts a group at the top of the unpinned tabs.
        let pinned = tree.shortcut_group_position(4).unwrap();
        assert_eq!(
            (pinned.panel, pinned.parent, pinned.pinned, pinned.index),
            (0, None, false, 0)
        );
        tree.set_flat(true);
        assert!(tree.shortcut_group_position(3).is_some());
    }

    #[test]
    fn move_branch_set_moves_nothing_when_the_target_is_carried_by_any_root() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::PanelEnd);
        let into_carried = Drop {
            panel: 0,
            parent: Some(3),
            before: None,
        };
        tree.move_branch_set(&[1, 2], into_carried);
        assert_eq!(tree.panel_tab_ids(0, false), [1, 2, 3, 4]);
        assert_eq!(tree.parent_tab(1), None);
    }

    #[test]
    fn move_branch_set_moves_every_root_with_its_children_in_order() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::PanelEnd);
        let into_last = Drop {
            panel: 0,
            parent: Some(4),
            before: None,
        };
        tree.move_branch_set(&[1, 2], into_last);
        assert_eq!(tree.panel_tab_ids(0, false), [4, 1, 2, 3]);
        assert_eq!(
            [1, 2, 3].map(|id| tree.parent_tab(id)),
            [Some(4), Some(4), Some(2)]
        );
    }

    #[test]
    fn a_selection_starting_with_a_pin_cannot_be_flattened() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(9, 0, Placement::PanelEnd);
        tree.set_pinned(9, true);
        assert!(!tree.can_flatten(&[9, 2]));
        assert!(tree.can_flatten(&[1, 2]));
    }

    fn flatten_fixture() -> TabTree {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::LastChildOf(4));
        tree.insert(6, 0, Placement::LastChildOf(5));
        tree.insert(9, 0, Placement::PanelEnd);
        tree.set_pinned(9, true);
        tree.insert(20, 1, Placement::PanelEnd);
        tree.insert(21, 1, Placement::LastChildOf(20));
        tree
    }

    #[test]
    fn flatten_command_uses_the_shallowest_unpinned_root_in_its_panel() {
        let mut tree = flatten_fixture();
        tree.fold(5);
        tree.flatten_command_tabs(&[9, 2, 6, 21]);
        let parents: Vec<_> = [2, 3, 6, 9, 21]
            .into_iter()
            .map(|id| tree.parent_tab(id))
            .collect();
        assert_eq!(parents, [Some(1), Some(1), Some(1), None, Some(20)]);
        // Tab 5 lost its only child, so it has nothing left to fold.
        assert!(!tree.is_folded(5));
    }

    #[test]
    fn flatten_command_on_a_leaf_flattens_its_parent_and_is_inert_when_flat() {
        let mut tree = flatten_fixture();
        tree.set_flat(true);
        tree.flatten_command_tabs(&[2]);
        assert_eq!(tree.parent_tab(3), Some(2));
        tree.set_flat(false);
        tree.flatten_command_tabs(&[3]);
        assert_eq!(tree.parent_tab(3), Some(1));
    }

    #[test]
    fn replacing_selection_preserves_first_id_and_clears_previous_scope() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        tree.insert(4, 1, Placement::PanelEnd);
        tree.set_pinned(3, true);
        tree.fold(1);
        let mut selection = TabSelection::default();
        selection.select_ids(vec![4, 1, 4, 2]);
        assert_eq!(
            selection.in_selection_order().collect::<Vec<_>>(),
            [4, 1, 2]
        );
        assert_eq!(selection.anchor, Some(4));
        selection.select_panel(&tree, 0);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [1, 2]);
        assert_eq!(selection.anchor, Some(1));
        selection.select_panel(&tree, 2);
        assert!(selection.is_empty());
        assert_eq!(selection.anchor, None);
    }

    #[test]
    fn menu_targets_include_hidden_selected_descendants_and_global_pins() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        tree.insert(4, 1, Placement::PanelEnd);
        tree.insert(5, 1, Placement::PanelEnd);
        tree.set_pinned(3, true);
        tree.set_pinned(5, true);
        tree.fold(1);
        let mut selection = TabSelection::default();
        selection.select_ids(vec![5, 2, 4, 1, 3, 999]);
        assert_eq!(selection.menu_targets(&tree, 1), [1, 2]);
        assert_eq!(selection.menu_targets(&tree, 3), [3, 5]);
        assert!(selection.menu_targets(&tree, 999).is_empty());
        selection.select_ids(vec![999]);
        assert!(selection.menu_targets(&tree, 999).is_empty());
        assert_eq!(selection.menu_targets(&tree, 1), [1]);
    }

    #[test]
    fn menu_primary_uses_earliest_selected_target_even_when_first_selection_is_absent() {
        let mut selection = TabSelection::default();
        selection.select_ids(vec![8, 9, 2, 4]);
        assert_eq!(selection.first_menu_target(&[4, 77, 2, 4]), Some(2));
        assert_eq!(selection.first_menu_target(&[77, 78]), Some(77));
        assert_eq!(selection.first_menu_target(&[77]), Some(77));
        assert_eq!(selection.first_menu_target(&[]), None);
    }

    #[test]
    fn branch_roots_omit_covered_tabs_but_preserve_requested_order() {
        let mut tree = TabTree::new();
        tree.insert(10, 1, Placement::PanelStart);
        tree.insert(11, 1, Placement::LastChildOf(10));
        tree.insert(12, 1, Placement::LastChildOf(11));
        tree.insert(20, 2, Placement::PanelStart);
        tree.insert(21, 2, Placement::PanelEnd);
        tree.set_pinned(21, true);
        tree.fold(10);
        assert_eq!(
            tree.branch_roots(&[12, 21, 20, 21, 99, 10, 12]),
            [21, 20, 21, 99, 10]
        );
        assert_eq!(tree.branch_roots(&[12, 12]), [12, 12]);
        tree.insert(22, 2, Placement::LastChildOf(20));
        assert_eq!(tree.branch_roots(&[22, 12, 20, 10, 20]), [20, 10, 20]);
        assert_eq!(tree.branch_roots(&[12, 22, 11]), [22, 11]);
    }

    #[test]
    fn flatten_menu_enablement_respects_tree_relationships_and_selection_depths() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(1));
        tree.insert(4, 0, Placement::PanelEnd);
        tree.insert(5, 0, Placement::PanelEnd);
        tree.set_pinned(5, true);

        assert!(!tree.can_flatten(&[]));
        assert!(!tree.can_flatten(&[5]));
        assert!(!tree.can_flatten(&[4]));
        assert!(tree.can_flatten(&[1]));
        assert!(tree.can_flatten(&[2]));
        assert!(!tree.can_flatten(&[2, 3]));
        assert!(!tree.can_flatten(&[1, 4]));
        assert!(tree.can_flatten(&[4, 2]));
        assert!(tree.can_flatten(&[2, 4]));
    }

    #[test]
    fn sorting_one_child_reorders_only_its_siblings_and_keeps_their_subtrees() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::LastChildOf(4));
        tree.insert(6, 0, Placement::LastChildOf(4));
        tree.insert(7, 0, Placement::PanelEnd);
        tree.insert(8, 0, Placement::LastChildOf(7));
        tree.insert(9, 0, Placement::LastChildOf(7));
        tree.fold(4);
        tree.sort_branches(&[2], false, |a, b| b.cmp(&a));
        assert_eq!(
            tree.ordered_ids().collect::<Vec<_>>(),
            [1, 4, 5, 6, 2, 3, 7, 8, 9]
        );
        assert_eq!(tree.branch(4), [4, 5, 6]);
        assert_eq!(tree.branch(2), [2, 3]);
        assert!(tree.is_folded(4));
    }

    #[test]
    fn sorting_selected_siblings_keeps_display_order_for_equal_keys() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        for (id, parent) in [(2, 1), (3, 2), (4, 1), (5, 1), (6, 5), (7, 1), (8, 7)] {
            tree.insert(id, 0, Placement::LastChildOf(parent));
        }
        let title = |id| match id {
            2 => "Zebra",
            5 | 7 => "Atlas",
            _ => panic!("unselected tab {id} was compared"),
        };
        tree.sort_branches(&[7, 2, 5], false, |left, right| {
            title(left).cmp(title(right))
        });

        assert_eq!(tree.panel_tab_ids(0, false), [1, 5, 6, 7, 8, 2, 3, 4]);
        assert_eq!(tree.parent_tab(6), Some(5));
        assert_eq!(tree.parent_tab(8), Some(7));
        assert_eq!(tree.parent_tab(3), Some(2));
    }

    #[test]
    fn sorting_hidden_selections_preserves_peer_scope_and_flat_mode() {
        let mut tree = TabTree::new();
        for id in [1, 4, 7] {
            tree.insert(id, 0, Placement::PanelEnd);
            tree.insert(id + 1, 0, Placement::LastChildOf(id));
            tree.insert(id + 2, 0, Placement::LastChildOf(id));
        }
        tree.fold(1);
        let mut duplicate = tree.clone();
        duplicate.sort_branches(&[2, 4, 4], false, |a, b| b.cmp(&a));
        assert_eq!(
            duplicate.ordered_ids().collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6, 7, 8, 9]
        );
        tree.sort_branches(&[2, 4], false, |a, b| b.cmp(&a));
        assert_eq!(
            tree.ordered_ids().collect::<Vec<_>>(),
            [7, 8, 9, 4, 5, 6, 1, 2, 3]
        );
        tree.set_flat(true);
        tree.sort_branches(&[2, 3, 99], false, |a, b| b.cmp(&a));
        assert_eq!(
            tree.ordered_ids().collect::<Vec<_>>(),
            [7, 8, 9, 4, 5, 6, 1, 3, 2]
        );
        tree.set_flat(false);
        assert!(tree.is_folded(1));
    }

    #[test]
    fn sort_subtrees_orders_folded_descendants_without_sorting_unselected_branches() {
        let mut tree = TabTree::new();
        for parent in [1, 4, 7] {
            tree.insert(parent, 0, Placement::PanelEnd);
            for child in [parent + 1, parent + 2] {
                tree.insert(child, 0, Placement::LastChildOf(parent));
            }
        }
        tree.fold(1);
        tree.sort_subtrees(&[2, 7, 1, 7, 99], |a, b| b.cmp(&a));
        assert_eq!(
            tree.ordered_ids().collect::<Vec<_>>(),
            [7, 9, 8, 1, 3, 2, 4, 5, 6]
        );
        assert!(tree.is_folded(1));
    }

    #[test]
    fn sorting_subtrees_reorders_siblings_at_each_level() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        for (id, parent) in [(2, 1), (3, 2), (5, 2), (4, 1)] {
            tree.insert(id, 0, Placement::LastChildOf(parent));
        }
        tree.sort_subtrees(&[1], |a, b| b.cmp(&a));
        assert_eq!(tree.ordered_ids().collect::<Vec<_>>(), [1, 4, 2, 5, 3]);
        assert_eq!(tree.branch(2), [2, 5, 3]);
    }

    #[test]
    fn sorting_single_selected_siblings_in_separate_branches_leaves_tree_unchanged() {
        let mut tree = TabTree::new();
        for (root, panel) in [(1, 0), (3, 0), (5, 1)] {
            tree.insert(root, panel, Placement::PanelEnd);
            tree.insert(root + 1, panel, Placement::LastChildOf(root));
        }
        tree.insert(7, 1, Placement::PanelEnd);
        tree.set_pinned(7, true);
        tree.fold(5);
        let before = tree.clone();
        tree.sort_branches(&[4, 6, 2, 7, 99], false, |_, _| {
            panic!("selected siblings belong to different groups")
        });
        assert_eq!(tree, before);
    }

    #[test]
    fn sorting_subtrees_keeps_single_child_groups_attached_to_sorted_roots() {
        let mut tree = TabTree::new();
        for root in [1, 4] {
            tree.insert(root, 0, Placement::PanelEnd);
            tree.insert(root + 1, 0, Placement::LastChildOf(root));
            tree.insert(root + 2, 0, Placement::LastChildOf(root + 1));
        }
        tree.fold(1);
        let comparisons = std::cell::RefCell::new(Vec::new());
        tree.sort_subtrees(&[1, 4], |a, b| {
            comparisons.borrow_mut().push((a, b));
            b.cmp(&a)
        });
        assert_eq!(tree.ordered_ids().collect::<Vec<_>>(), [4, 5, 6, 1, 2, 3]);
        assert_eq!(tree.branch(1), [1, 2, 3]);
        assert_eq!(tree.branch(4), [4, 5, 6]);
        assert!(tree.is_folded(1));
        assert!(!comparisons.borrow().is_empty());
        assert!(
            comparisons
                .borrow()
                .iter()
                .all(|&(a, b)| [1, 4].contains(&a) && [1, 4].contains(&b))
        );
    }

    #[test]
    fn transferring_panel_batches_matches_individual_branch_moves() {
        for limit in [None, Some(0), Some(1), Some(2)] {
            for (from, to) in [(0, 1), (1, 0), (0, 3), (0, 0), (1, 1), (2, 2), (3, 0)] {
                let mut tree = TabTree::new();
                for (root, panel) in [(1, 0), (4, 1), (7, 0), (10, 2)] {
                    tree.insert(root, panel, Placement::PanelEnd);
                    tree.insert(root + 1, panel, Placement::LastChildOf(root));
                    tree.insert(root + 2, panel, Placement::LastChildOf(root + 1));
                    tree.fold(root);
                }
                tree.insert(99, 0, Placement::PanelEnd);
                tree.set_pinned(99, true);
                tree.set_depth_limit(limit);
                let mut expected = tree.clone();
                let regular = expected.panel_tab_ids(from, false);
                for root in expected.branch_roots(&regular) {
                    expected.move_to_panel(root, to, false);
                }
                for node in expected
                    .nodes
                    .iter_mut()
                    .filter(|node| node.pinned && node.panel == from)
                {
                    node.panel = to;
                }
                tree.transfer_panel_tabs(from, to);
                assert_eq!(tree, expected, "from={from}, to={to}, limit={limit:?}");
            }
        }
    }

    #[test]
    fn panel_iteration_includes_hidden_tabs_and_optionally_local_pins() {
        let mut tree = TabTree::new();
        tree.insert(7, 1, Placement::PanelEnd);
        tree.insert(8, 1, Placement::LastChildOf(7));
        tree.insert(9, 1, Placement::PanelEnd);
        tree.insert(10, 2, Placement::PanelEnd);
        tree.insert(11, 2, Placement::PanelEnd);
        tree.set_pinned(9, true);
        tree.set_pinned(11, true);
        tree.fold(7);
        assert_eq!(
            tree.iter_panel_tab_ids(1, false).collect::<Vec<_>>(),
            [7, 8]
        );
        let expected: Vec<_> = tree
            .ordered_ids()
            .filter(|id| [7, 8, 9].contains(id))
            .collect();
        assert_eq!(
            tree.iter_panel_tab_ids(1, true).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(tree.iter_panel_tab_ids(3, true).count(), 0);
        assert_eq!(
            tree.iter_panel_tab_ids(1, false).find(|&id| id == 8),
            Some(8)
        );
    }

    #[test]
    fn transferring_a_pins_only_panel_preserves_global_pin_order_and_other_branches() {
        let mut tree = TabTree::new();
        for (id, panel) in [(1, 0), (2, 1), (3, 0), (4, 2)] {
            tree.insert(id, panel, Placement::PanelEnd);
            tree.set_pinned(id, true);
        }
        tree.insert(5, 1, Placement::PanelEnd);
        tree.insert(6, 1, Placement::LastChildOf(5));
        tree.insert(7, 2, Placement::PanelEnd);
        tree.fold(5);
        tree.transfer_panel_tabs(0, 1);
        assert!(tree.panel_tab_ids(0, true).is_empty());
        assert_eq!(tree.pinned(), [1, 2, 3, 4]);
        assert_eq!(tree.pins_in_scope(Some(1)), [1, 2, 3]);
        assert_eq!(tree.pins_in_scope(Some(2)), [4]);
        assert_eq!(tree.branch(5), [5, 6]);
        assert_eq!(tree.panel_tab_ids(2, false), [7]);
        assert!(tree.is_folded(5));
    }

    #[test]
    fn removing_a_panel_can_transfer_branches_and_pins_without_recreating_tabs() {
        let mut tree = TabTree::new();
        tree.insert(101, 41, Placement::PanelStart);
        tree.insert(102, 41, Placement::LastChildOf(101));
        tree.insert(103, 41, Placement::PanelEnd);
        tree.set_pinned(103, true);
        tree.insert(104, 2, Placement::PanelStart);
        tree.fold(101);
        tree.transfer_panel_tabs(41, 2);
        assert!(tree.panel_tab_ids(41, true).is_empty());
        assert_eq!(tree.panel_tab_ids(2, false), [104, 101, 102]);
        assert_eq!(tree.branch(101), [101, 102]);
        assert_eq!(
            tree.rows(2).iter().map(|row| row.id).collect::<Vec<_>>(),
            [104, 101]
        );
        assert_eq!(tree.pinned(), [103]);
        assert_eq!(tree.panel(103), Some(2));
        tree.expand_panel(2);
        assert_eq!(
            tree.rows(2).iter().map(|row| row.id).collect::<Vec<_>>(),
            [104, 101, 102]
        );
    }
}
