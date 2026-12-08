use std::collections::HashSet;

use crate::engine::TabId;

mod commands;
mod menu;
mod pinned;
mod restore;

pub use commands::{Direction, TreeMove};
mod session_nodes;
pub use menu::{TabNavigation, TabPosition};
pub use pinned::PinSlot;
pub(crate) use session_nodes::SessionNode;

mod window_state;

mod closing;
#[cfg(test)]
mod invariant_fuzz;
mod policy;
pub use closing::{CloseChildren, ClosePlan, ClosePolicy, CloseWarning, Successor};
pub use policy::Expansion;
pub use restore::ClosedPosition;

/// Identifies a tab panel.
pub type PanelId = usize;

/// Stores tabs in display order, with each branch in pre-order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabTree {
    nodes: Vec<Node>,
    recent_tabs: Vec<TabId>,
    activity: u64,
    depth_limit: Option<usize>,
    flat: bool,
}

/// One tab's tree and display state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Node {
    id: TabId,
    panel: PanelId,
    parent: Option<TabId>,
    pinned: bool,
    folded: bool,
    last_used: u64,
}

/// Selects where a new tab enters the display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Insert at the start of the panel's unpinned tabs.
    PanelStart,
    /// Insert at the end of the panel, top level.
    PanelEnd,
    /// Insert before the opener as its sibling.
    BeforeOpener(TabId),
    /// Insert after the opener's branch as its sibling.
    AfterOpenerBranch(TabId),
    /// Insert immediately after the opener, before existing children.
    FirstChildOf(TabId),
    /// Insert as the last child of a tab.
    LastChildOf(TabId),
}

/// A visible unpinned tab row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// Panel identifier.
    pub panel: PanelId,
    /// Tab identifier.
    pub id: TabId,
    /// Tree depth.
    pub level: usize,
    /// Whether the tab has children.
    pub is_parent: bool,
    /// Whether the tab hides its descendants.
    pub folded: bool,
    /// Number of descendants, including hidden descendants.
    pub branch_len: usize,
}

/// A destination position for a branch move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drop {
    /// Destination panel.
    pub panel: PanelId,
    /// Parent tab, or `None` for a top-level tab.
    pub parent: Option<TabId>,
    /// Sibling before which to insert, or `None` to append.
    pub before: Option<TabId>,
}

/// A pointer zone relative to a visible row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// Insert before the row.
    Before,
    /// Insert as the row's last child.
    Inside,
    /// Insert after the row.
    After,
}

/// Explicit sidebar selection, independent of the page with keyboard focus.
#[derive(Default)]
pub struct TabSelection {
    selected: indexmap::IndexSet<TabId>,
    anchor: Option<TabId>,
}

impl TabSelection {
    pub fn is_empty(&self) -> bool {
        self.selected.is_empty()
    }

    pub fn contains(&self, id: TabId) -> bool {
        self.selected.contains(&id)
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.selected.is_empty();
        self.selected.clear();
        self.anchor = None;
        changed
    }

    pub fn forget(&mut self, id: TabId) {
        self.selected.shift_remove(&id);
        if self.anchor == Some(id) {
            self.anchor = None;
        }
    }

    pub fn toggle(&mut self, tree: &TabTree, id: TabId) {
        self.retain_selection_scope(tree, id);
        if !self.selected.shift_remove(&id) {
            self.selected.insert(id);
        }
        self.anchor = Some(id);
    }

    fn retain_selection_scope(&mut self, tree: &TabTree, id: TabId) {
        if self.selected.is_empty() {
            return;
        }
        let mut scope = tree.selection_scope(id);
        if self.selected.len() == 1 {
            self.selected
                .retain(|tab| scope.any(|visible| visible == *tab));
            return;
        }
        let visible: Vec<_> = scope
            .filter(|id| self.selected.contains(id))
            .take(self.selected.len())
            .collect();
        if visible.len() != self.selected.len() {
            let visible: HashSet<_> = visible.into_iter().collect();
            self.selected.retain(|tab| visible.contains(tab));
        }
    }

    pub fn select_range(&mut self, tree: &TabTree, active: TabId, id: TabId) {
        let anchor = self.anchor.unwrap_or(active);
        let Some((ids, anchor)) = collect_selection_range(tree.selection_scope(id), anchor, id)
        else {
            return;
        };
        self.select_ids(ids);
        self.anchor = Some(anchor);
    }
}

fn collect_selection_range(
    mut scope: impl Iterator<Item = TabId>,
    anchor: TabId,
    target: TabId,
) -> Option<(Vec<TabId>, TabId)> {
    let first = scope.find(|&id| id == anchor || id == target)?;
    if anchor == target {
        return Some((vec![target], target));
    }
    let last = if first == anchor { target } else { anchor };
    let mut selected = vec![first];
    for id in scope {
        selected.push(id);
        if id == last {
            return Some((selected, anchor));
        }
    }
    // A missing target leaves selection unchanged; a missing anchor selects the target alone.
    (first == target).then(|| (vec![target], target))
}

fn close_row_branches(rows: &mut [Row], ancestors: &mut Vec<usize>, parent: Option<TabId>) {
    let end = rows.len();
    while let Some(&index) = ancestors.last() {
        let row = &mut rows[index];
        if Some(row.id) == parent {
            break;
        }
        row.branch_len = end - index - 1;
        row.is_parent = row.branch_len > 0;
        ancestors.pop();
    }
}

impl TabTree {
    fn selection_scope(&self, id: TabId) -> impl Iterator<Item = TabId> + '_ {
        let target = self.index(id).map(|index| &self.nodes[index]);
        let pinned = target.is_some_and(|node| node.pinned);
        self.iter_visible_nodes(!pinned && !self.flat)
            .filter(move |(_, node)| {
                target.is_some_and(|target| {
                    if pinned {
                        node.pinned
                    } else {
                        !node.pinned && node.panel == target.panel
                    }
                })
            })
            .map(|(_, node)| node.id)
    }

    /// Creates an empty tree.
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            recent_tabs: Vec::new(),
            activity: 0,
            depth_limit: None,
            flat: false,
        }
    }

    /// Inserts a tab at the requested placement.
    pub fn insert(&mut self, id: TabId, panel: PanelId, placement: Placement) {
        if self.nodes.iter().any(|node| node.id == id) {
            return;
        }
        let (parent, index) = match placement {
            Placement::PanelStart => (None, self.panel_start(panel)),
            Placement::PanelEnd => (None, self.panel_end(panel)),
            Placement::BeforeOpener(opener)
            | Placement::AfterOpenerBranch(opener)
            | Placement::FirstChildOf(opener)
            | Placement::LastChildOf(opener) => self.relative_position(panel, opener, placement),
        };
        self.nodes.insert(index, Node::new(id, panel, parent));
        self.enforce_depth_limit();
    }

    fn relative_position(
        &self,
        panel: PanelId,
        opener: TabId,
        placement: Placement,
    ) -> (Option<TabId>, usize) {
        let Some(index) = self.eligible_opener(opener, panel) else {
            return (None, self.panel_start(panel));
        };
        let node = &self.nodes[index];
        match placement {
            Placement::BeforeOpener(_) => (node.parent, index),
            Placement::AfterOpenerBranch(_) => (node.parent, self.branch_end_at(index)),
            Placement::FirstChildOf(_) => (Some(opener), index + 1),
            Placement::LastChildOf(_) => (Some(opener), self.branch_end_at(index)),
            Placement::PanelStart | Placement::PanelEnd => unreachable!("not a relative placement"),
        }
    }

    fn eligible_opener(&self, id: TabId, panel: PanelId) -> Option<usize> {
        let index = self.index(id)?;
        let node = &self.nodes[index];
        (node.panel == panel && !node.pinned).then_some(index)
    }

    /// Returns the tab's panel.
    pub fn panel(&self, id: TabId) -> Option<PanelId> {
        self.index(id).map(|index| self.nodes[index].panel)
    }

    pub fn parent_tab(&self, id: TabId) -> Option<TabId> {
        self.nodes[self.index(id)?].parent
    }

    pub fn ordered_ids(&self) -> impl Iterator<Item = TabId> + '_ {
        self.nodes.iter().map(|node| node.id)
    }

    /// Returns whether the tab is pinned.
    pub fn is_pinned(&self, id: TabId) -> bool {
        self.index(id).is_some_and(|index| self.nodes[index].pinned)
    }

    /// Returns whether the tab has direct children.
    pub fn is_parent(&self, id: TabId) -> bool {
        self.index(id).is_some_and(|index| self.is_parent_at(index))
    }

    fn is_parent_at(&self, index: usize) -> bool {
        self.nodes
            .get(index + 1)
            .is_some_and(|next| next.parent == Some(self.nodes[index].id))
    }

    fn selected_move_ids(&self, ids: &[TabId], include_folded_descendants: bool) -> Vec<TabId> {
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut included = Vec::new();
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            if !selected.contains(&node.id) {
                index += 1;
                continue;
            }
            let end = if include_folded_descendants && node.folded {
                self.branch_end_at(index)
            } else {
                index + 1
            };
            included.extend(self.nodes[index..end].iter().map(|node| node.id));
            index = end;
        }
        included
    }

    fn unfold_leaves(&mut self) {
        let parents: HashSet<_> = self.nodes.iter().filter_map(|node| node.parent).collect();
        for node in &mut self.nodes {
            node.folded &= parents.contains(&node.id);
        }
    }

    /// Returns the display index of a visible, unpinned tab in a panel.
    pub fn visible_row_index(&self, panel: PanelId, id: TabId) -> Option<usize> {
        self.iter_visible_panel_ids(panel).position(|tab| tab == id)
    }

    fn iter_visible_panel_ids(&self, panel: PanelId) -> impl Iterator<Item = TabId> + '_ {
        self.iter_visible_nodes(!self.flat)
            .filter(move |(_, node)| !node.pinned && node.panel == panel)
            .map(|(_, node)| node.id)
    }

    /// Returns visible unpinned rows in a panel.
    pub fn rows(&self, panel: PanelId) -> Vec<Row> {
        let all = self.unfolded_rows(panel);
        let mut rows = Vec::new();
        let mut index = 0;
        while let Some(row) = all.get(index) {
            rows.push(*row);
            let hidden = if row.folded { row.branch_len } else { 0 };
            index += 1 + hidden;
        }
        rows
    }

    /// Returns all unpinned rows in a panel without applying its folds.
    pub fn unfolded_rows(&self, panel: PanelId) -> Vec<Row> {
        let nodes = self
            .nodes
            .iter()
            .filter(|node| !node.pinned && node.panel == panel);
        let mut rows: Vec<Row> = Vec::new();
        let mut ancestors: Vec<usize> = Vec::new();
        for node in nodes {
            let parent = if self.flat { None } else { node.parent };
            close_row_branches(&mut rows, &mut ancestors, parent);
            let level = ancestors.len();
            ancestors.push(rows.len());
            rows.push(Row {
                panel,
                id: node.id,
                level,
                is_parent: false,
                folded: !self.flat && node.folded,
                branch_len: 0,
            });
        }
        close_row_branches(&mut rows, &mut ancestors, None);
        rows
    }

    /// Returns pinned tab identifiers in global display order.
    pub fn pinned(&self) -> Vec<TabId> {
        self.pins_in_scope(None)
    }

    /// Changes pin state and applies the configured placement rules.
    pub fn set_pinned(&mut self, id: TabId, pinned: bool) {
        let Some(index) = self.index(id) else { return };
        if self.nodes[index].pinned == pinned {
            return;
        }
        if pinned {
            let end = self.branch_end_at(index);
            let parent = self.nodes[index].parent;
            self.reparent_direct_children(index, end);
            let mut moved = self.nodes.remove(index);
            moved.parent = None;
            moved.pinned = true;
            // Its children stay in the panel, so the pin has nothing left to fold.
            moved.folded = false;
            let pin_end = self.nodes.iter().take_while(|entry| entry.pinned).count();
            self.nodes.insert(pin_end, moved);
            self.clear_empty_fold(parent);
        } else {
            let mut moved = self.nodes.remove(index);
            moved.pinned = false;
            moved.parent = None;
            let panel = moved.panel;
            let panel_start = self.panel_start(panel);
            self.nodes.insert(panel_start, moved);
        }
    }

    fn reparent_direct_children(&mut self, index: usize, end: usize) {
        let node = &self.nodes[index];
        let id = node.id;
        let parent = node.parent;
        for child in &mut self.nodes[index + 1..end] {
            if child.parent == Some(id) {
                child.parent = parent;
            }
        }
    }

    /// Counts unpinned tabs in a panel.
    pub fn count(&self, panel: PanelId) -> usize {
        self.nodes
            .iter()
            .filter(|node| !node.pinned && node.panel == panel)
            .count()
    }

    /// Returns the tab and its descendants in display order.
    pub fn branch(&self, id: TabId) -> Vec<TabId> {
        let Some(index) = self.index(id) else {
            return Vec::new();
        };
        let end = self.branch_end_at(index);
        self.nodes[index..end].iter().map(|node| node.id).collect()
    }

    /// Moves a tab and its branch to the requested sibling position.
    pub fn move_branch(&mut self, id: TabId, drop: Drop) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        let end = self.branch_end_at(index);
        if !self.validate_drop(drop, index..end) {
            return false;
        }
        let parent = self.nodes[index].parent;
        self.relocate_branch(index..end, drop);
        self.enforce_depth_limit();
        self.clear_empty_fold(parent);
        true
    }

    fn validate_drop(&self, drop: Drop, branch: std::ops::Range<usize>) -> bool {
        if let Some(parent) = drop.parent {
            let Some(parent_index) = self.index(parent) else {
                return false;
            };
            if branch.contains(&parent_index)
                || self.nodes[parent_index].panel != drop.panel
                || self.nodes[parent_index].pinned
            {
                return false;
            }
        }
        if let Some(before) = drop.before {
            let Some(before_index) = self.index(before) else {
                return false;
            };
            if branch.contains(&before_index)
                || self.nodes[before_index].parent != drop.parent
                || self.nodes[before_index].panel != drop.panel
            {
                return false;
            }
        }
        true
    }

    fn insertion_index(&self, drop: Drop) -> usize {
        if let Some(before) = drop.before {
            return self.index(before).unwrap();
        }
        if let Some(parent) = drop.parent {
            return self.branch_end_index(parent);
        }
        self.nodes
            .iter()
            .rposition(|node| !node.pinned && node.panel == drop.panel)
            .map_or_else(|| self.panel_start(drop.panel), |i| self.branch_end_at(i))
    }

    fn relocate_branch(&mut self, range: std::ops::Range<usize>, drop: Drop) {
        let mut moving: Vec<Node> = self.nodes.drain(range).collect();
        let insert_at = self.insertion_index(drop);
        moving[0].pinned = false;
        moving[0].parent = drop.parent;
        for node in &mut moving {
            node.panel = drop.panel;
        }
        self.nodes.splice(insert_at..insert_at, moving);
    }

    /// Moves only this tab, promoting its children in the source panel.
    pub fn move_single_tab_to_panel_end(&mut self, id: TabId, panel: PanelId) -> bool {
        let Some(index) = self.index(id) else {
            return false;
        };
        if self.nodes[index].panel == panel {
            return false;
        }
        let parent = self.nodes[index].parent;
        if !self.nodes[index].pinned {
            let end = self.branch_end_at(index);
            self.reparent_direct_children(index, end);
        }
        self.nodes.remove(index);
        let destination = self.panel_end(panel);
        self.nodes.insert(destination, Node::new(id, panel, None));
        self.clear_empty_fold(parent);
        true
    }

    /// Moves a tab branch to the requested edge of a panel as a top-level tab.
    pub fn move_to_panel(&mut self, id: TabId, panel: PanelId, start: bool) {
        let before = start.then(|| self.first_other_root(id, panel)).flatten();
        self.move_branch(
            id,
            Drop {
                panel,
                parent: None,
                before,
            },
        );
    }

    fn first_other_root(&self, id: TabId, panel: PanelId) -> Option<TabId> {
        self.nodes
            .iter()
            .find(|node| {
                node.id != id && node.panel == panel && node.parent.is_none() && !node.pinned
            })
            .map(|node| node.id)
    }

    fn index(&self, id: TabId) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }
    fn level(&self, id: TabId) -> usize {
        self.ancestor_nodes_at(self.index(id).unwrap()).count()
    }
    fn branch_end_index(&self, id: TabId) -> usize {
        self.branch_end_at(self.index(id).unwrap())
    }

    fn branch_end_at(&self, index: usize) -> usize {
        let id = self.nodes[index].id;
        let start = index + 1;
        if self.nodes.get(start).and_then(|node| node.parent) != Some(id) {
            return start;
        }
        // In preorder, a descendant's parent is on the current ancestor path.
        let mut ancestors = vec![id];
        for (index, node) in self.nodes.iter().enumerate().skip(start) {
            while ancestors
                .last()
                .is_some_and(|&ancestor| Some(ancestor) != node.parent)
            {
                ancestors.pop();
            }
            if ancestors.is_empty() {
                return index;
            }
            ancestors.push(node.id);
        }
        self.nodes.len()
    }
    fn panel_start(&self, panel: PanelId) -> usize {
        self.nodes
            .iter()
            .position(|node| !node.pinned && node.panel == panel)
            .unwrap_or(self.nodes.len())
    }
    fn panel_end(&self, panel: PanelId) -> usize {
        self.nodes
            .iter()
            .rposition(|node| !node.pinned && node.panel == panel)
            .map_or(self.nodes.len(), |index| index + 1)
    }
    fn iter_visible_nodes(&self, respect_folds: bool) -> impl Iterator<Item = (usize, &Node)> {
        let mut index = 0;
        std::iter::from_fn(move || {
            let current = index;
            let node = self.nodes.get(current)?;
            index = if respect_folds && node.folded {
                self.branch_end_at(current)
            } else {
                current + 1
            };
            Some((current, node))
        })
    }
}

impl Node {
    fn new(id: TabId, panel: PanelId, parent: Option<TabId>) -> Self {
        Self {
            id,
            panel,
            parent,
            pinned: false,
            folded: false,
            last_used: 0,
        }
    }
}

impl Default for TabTree {
    fn default() -> Self {
        Self::new()
    }
}

/// Converts a pointer position to a sibling or child drop destination.
pub fn drop_target(rows: &[Row], row: usize, zone: Zone, level_offset: i32) -> Drop {
    let Some(current) = rows.get(row) else {
        return Drop {
            panel: 0,
            parent: None,
            before: None,
        };
    };
    // Sidebery treats "before row r" as the gap after row r - 1.
    if zone == Zone::Before && row > 0 {
        return drop_target(rows, row - 1, Zone::After, level_offset);
    }
    match zone {
        Zone::Inside => Drop {
            panel: current.panel,
            parent: Some(current.id),
            before: None,
        },
        Zone::Before => boundary_drop(rows, current, row, level_offset),
        Zone::After if row + 1 == rows.len() => boundary_drop(rows, current, row + 1, level_offset),
        Zone::After => between_rows_drop(rows, row + 1, level_offset),
    }
}

fn boundary_drop(rows: &[Row], current: &Row, after: usize, level_offset: i32) -> Drop {
    let at_end = after == rows.len();
    let (from, level) = if at_end {
        (
            after - 1,
            current.level.saturating_sub(outdent_distance(level_offset)),
        )
    } else {
        (after, current.level)
    };
    Drop {
        panel: current.panel,
        parent: parent_for_level(rows, from, level),
        before: rows.get(after).map(|next| next.id),
    }
}

fn between_rows_drop(rows: &[Row], after: usize, level_offset: i32) -> Drop {
    let previous = rows[after - 1];
    let next = rows[after];
    if next_parent(rows, after) == Some(previous.id) {
        return Drop {
            panel: previous.panel,
            parent: Some(previous.id),
            before: Some(next.id),
        };
    }
    let level = previous
        .level
        .saturating_sub(outdent_distance(level_offset))
        .max(next.level);
    let parent = parent_for_level(rows, after - 1, level);
    Drop {
        panel: previous.panel,
        parent,
        before: Some(next.id),
    }
}

fn outdent_distance(level_offset: i32) -> usize {
    (-level_offset).max(0) as usize
}

fn next_parent(rows: &[Row], row: usize) -> Option<TabId> {
    let level = rows[row].level;
    rows[..row]
        .iter()
        .rev()
        .find(|candidate| candidate.level + 1 == level)
        .map(|candidate| candidate.id)
}

fn parent_for_level(rows: &[Row], from: usize, level: usize) -> Option<TabId> {
    if level == 0 {
        return None;
    }
    ancestor_at_level(rows, from, level - 1)
}

/// `from` is always a valid row: `drop_target` rejects out-of-range rows before any caller.
fn ancestor_at_level(rows: &[Row], from: usize, level: usize) -> Option<TabId> {
    rows[..=from]
        .iter()
        .rev()
        .find(|candidate| candidate.level == level)
        .map(|candidate| candidate.id)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{
        CloseChildren, ClosePolicy, CloseWarning, Drop, Expansion, Placement, Row, Successor,
        TabId, TabNavigation, TabSelection, TabTree, Zone, drop_target,
    };

    fn tree() -> TabTree {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::AfterOpenerBranch(1));
        tree
    }

    #[test]
    fn branch_boundaries_survive_backtracking_and_adjacent_folded_branches() {
        let mut tree = tree();
        tree.insert(6, 0, Placement::LastChildOf(5));
        tree.insert(7, 0, Placement::LastChildOf(6));
        tree.insert(8, 0, Placement::LastChildOf(5));
        assert_eq!(tree.branch(1), [1, 2, 3, 4]);
        assert_eq!(tree.branch(2), [2, 3]);
        assert_eq!(tree.branch(5), [5, 6, 7, 8]);
        tree.set_folded(1, true);
        tree.set_folded(5, true);
        assert_eq!(tree.iter_visible_panel_ids(0).collect::<Vec<_>>(), [1, 5]);
        tree.set_folded(5, false);
        assert_eq!(
            tree.iter_visible_panel_ids(0).collect::<Vec<_>>(),
            [1, 5, 6, 7, 8]
        );
    }

    fn ids(tree: &TabTree) -> Vec<TabId> {
        tree.nodes.iter().map(|node| node.id).collect()
    }

    fn drop_rows(ids: &[(TabId, usize)]) -> Vec<Row> {
        ids.iter()
            .map(|(id, level)| Row {
                panel: 7,
                id: *id,
                level: *level,
                is_parent: false,
                folded: false,
                branch_len: 0,
            })
            .collect()
    }

    #[test]
    fn visible_tab_scan_skips_nested_folds_and_preserves_panel_order() {
        let mut tree = tree();
        tree.fold(2);
        tree.fold(1);
        tree.insert(6, 1, Placement::PanelEnd);
        tree.insert(7, 1, Placement::LastChildOf(6));
        tree.insert(8, 1, Placement::PanelEnd);
        tree.set_pinned(8, true);
        assert_eq!(tree.ordered_unpinned(None, true), [1, 5, 6, 7]);
        assert_eq!(tree.ordered_unpinned(Some(1), true), [6, 7]);
        assert_eq!(tree.ordered_unpinned(None, false), [1, 2, 3, 4, 5, 6, 7]);
        tree.set_folded(1, false);
        assert_eq!(tree.ordered_unpinned(None, true), [1, 2, 4, 5, 6, 7]);
        tree.set_flat(true);
        // This command uses stored folds even when display rows are flat.
        assert_eq!(tree.ordered_unpinned(None, true), [1, 2, 4, 5, 6, 7]);
        assert_eq!(tree.ordered_unpinned(Some(0), true), [1, 2, 4, 5]);
        assert!(tree.ordered_unpinned(Some(2), true).is_empty());
    }

    #[test]
    fn branch_boundaries_include_nested_siblings_but_not_adjacent_subtrees() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        for (id, parent) in [(2, 1), (3, 2), (4, 3), (5, 1), (6, 5)] {
            tree.insert(id, 0, Placement::LastChildOf(parent));
        }
        tree.fold(1);
        tree.insert(7, 1, Placement::PanelEnd);
        tree.insert(8, 1, Placement::LastChildOf(7));
        tree.insert(90, 1, Placement::PanelEnd);
        tree.set_pinned(90, true);
        for (id, expected) in [
            (90, vec![90]),
            (1, vec![1, 2, 3, 4, 5, 6]),
            (2, vec![2, 3, 4]),
            (3, vec![3, 4]),
            (4, vec![4]),
            (5, vec![5, 6]),
            (6, vec![6]),
            (7, vec![7, 8]),
            (8, vec![8]),
        ] {
            assert_eq!(tree.branch(id), expected);
        }
        assert!(tree.branch(999).is_empty());
    }

    #[test]
    fn parent_status_and_fold_follow_child_promotion_and_relocation() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 1, Placement::PanelEnd);
        assert!(tree.is_parent(1));
        assert!(tree.is_parent(2));
        assert!(!tree.is_parent(3));
        tree.fold(1);
        tree.fold(2);
        tree.set_pinned(2, true);
        assert!(tree.is_parent(1));
        assert!(!tree.is_parent(2));
        assert_eq!(tree.parent(3), Some(1));
        tree.move_to_panel(3, 1, false);
        assert_eq!(tree.panel(3), Some(1));
        assert!(!tree.is_parent(1));
        assert!(!tree.is_folded(1));
        assert!(!tree.is_parent(999));
    }

    #[test]
    fn ancestor_walk_skips_preceding_siblings_and_retains_flat_mode_links() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        tree.insert(7, 1, Placement::LastChildOf(6));
        tree.insert(8, 0, Placement::LastChildOf(4));
        tree.fold(1);
        assert_eq!(tree.ancestors(8).collect::<Vec<_>>(), [4, 1]);
        assert!(tree.is_hidden(8));
        assert!(!tree.is_hidden(7));
        tree.set_flat(true);
        assert_eq!(tree.ancestors(8).collect::<Vec<_>>(), [4, 1]);
        assert!(!tree.is_hidden(8));
        tree.set_flat(false);
        tree.reveal_ancestors(8, Expansion::default());
        assert!(!tree.is_hidden(8));
        assert!(tree.ancestors(999).next().is_none());
    }

    #[test]
    fn visible_row_index_skips_pins_hidden_descendants_and_other_panels() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelStart);
        tree.insert(7, 0, Placement::PanelEnd);
        tree.set_pinned(7, true);
        tree.fold(2);
        assert_eq!(tree.visible_row_index(0, 4), Some(2));
        for id in [3, 6, 7, 999] {
            assert_eq!(tree.visible_row_index(0, id), None);
        }
        tree.set_flat(true);
        assert_eq!(tree.visible_row_index(0, 3), Some(2));
        assert_eq!(tree.visible_row_index(0, 4), Some(3));
        assert_eq!(tree.visible_row_index(1, 6), Some(0));
    }

    #[test]
    fn selecting_range_preserves_reverse_anchor_and_handles_absent_endpoints() {
        let mut tree = tree();
        tree.fold(2);
        let mut selection = TabSelection::default();
        selection.select_range(&tree, 5, 2);
        assert_eq!(
            selection.in_selection_order().collect::<Vec<_>>(),
            [2, 4, 5]
        );
        selection.select_range(&tree, 1, 4);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [4, 5]);
        selection.select_range(&tree, 1, 3);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [4, 5]);
        assert_eq!(selection.anchor, Some(5));
        selection.select_range(&tree, 1, 999);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [4, 5]);
        selection.select_ids(vec![3]);
        selection.select_range(&tree, 1, 2);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [2]);
        assert_eq!(selection.anchor, Some(2));
    }

    #[test]
    fn selection_toggles_and_ranges_only_over_visible_rows_in_scope() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelStart);
        tree.fold(2);
        let mut selection = TabSelection::default();
        selection.select_range(&tree, 1, 5);
        for id in [1, 2, 4, 5] {
            assert!(selection.contains(id));
        }
        assert!(!selection.contains(3));
        selection.toggle(&tree, 2);
        assert!(!selection.contains(2));
        selection.toggle(&tree, 6);
        assert!(selection.contains(6));
        assert!(!selection.contains(1));
        assert!(selection.clear());
        assert!(!selection.clear());
        selection.select_range(&tree, 5, 4);
        assert!(selection.contains(5));
        assert!(selection.contains(4));
        selection.forget(4);
        assert!(!selection.contains(4));
        // Forgetting another tab keeps the range anchor; forgetting the anchor clears it.
        assert_eq!(selection.anchor, Some(5));
        selection.forget(5);
        assert_eq!(selection.anchor, None);
    }

    #[test]
    fn toggling_keeps_cross_panel_pins_but_clears_scope_for_missing_target() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        tree.set_pinned(5, true);
        tree.set_pinned(6, true);
        let mut selection = TabSelection::default();
        selection.select_ids(vec![6, 1, 5]);
        selection.toggle(&tree, 5);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [6]);
        selection.toggle(&tree, 5);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [6, 5]);
        selection.toggle(&tree, 999);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [999]);
        selection.toggle(&tree, 999);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [999]);
        selection.toggle(&tree, 6);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [6]);
    }

    #[test]
    fn selecting_in_flat_mode_includes_folded_descendants_but_not_other_panels_or_pins() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        tree.insert(7, 0, Placement::PanelEnd);
        tree.set_pinned(7, true);
        tree.fold(2);
        tree.set_flat(true);
        let mut selection = TabSelection::default();
        selection.select_range(&tree, 1, 5);
        assert_eq!(
            selection.in_selection_order().collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        tree.set_flat(false);
        selection.toggle(&tree, 5);
        assert_eq!(
            selection.in_selection_order().collect::<Vec<_>>(),
            [1, 2, 4]
        );
        assert!(tree.is_folded(2));
    }

    #[test]
    fn toggling_a_tab_filters_hidden_and_other_panel_selections_in_place() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        tree.insert(7, 1, Placement::PanelEnd);
        tree.set_pinned(7, true);
        tree.fold(2);
        let mut selection = TabSelection::default();
        selection.select_ids(vec![5, 3, 6, 1, 7, 4]);
        selection.toggle(&tree, 4);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [5, 1]);
        selection.select_range(&tree, 1, 2);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [2, 4]);
        selection.toggle(&tree, 7);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [7]);
        selection.toggle(&tree, 7);
        assert!(selection.is_empty());
        selection.toggle(&tree, 6);
        assert_eq!(selection.in_selection_order().collect::<Vec<_>>(), [6]);
    }

    #[test]
    fn menu_targets_follow_display_order_and_ignore_unselected_context_tab() {
        let tree = tree();
        let mut selection = TabSelection::default();
        selection.toggle(&tree, 5);
        selection.toggle(&tree, 2);
        assert_eq!(selection.menu_targets(&tree, 5), [2, 5]);
        assert_eq!(selection.menu_targets(&tree, 1), [1]);
    }

    #[test]
    fn menu_primary_target_keeps_the_first_ctrl_click_instead_of_the_first_row() {
        let tree = tree();
        let mut selection = TabSelection::default();
        selection.toggle(&tree, 5);
        selection.toggle(&tree, 2);
        assert_eq!(selection.first_menu_target(&[2, 5]), Some(5));
        assert_eq!(selection.first_menu_target(&[1]), Some(1));
        selection.toggle(&tree, 5);
        assert_eq!(selection.first_menu_target(&[2]), Some(2));
    }

    #[test]
    fn closing_a_selection_excludes_covered_tabs_and_chooses_a_survivor() {
        let mut tree = tree();
        tree.fold(2);
        let (targets, doomed) = tree.close_targets(&[2, 3, 4], ClosePolicy::default());
        assert_eq!(targets, [2, 4]);
        assert_eq!(doomed, HashSet::from([2, 3, 4]));
        assert_eq!(tree.successor(2, 0, |id| !doomed.contains(&id)), Some(5));
    }

    #[test]
    fn closing_selection_retains_input_order_and_child_policy() {
        let mut tree = tree();
        tree.fold(2);
        tree.set_pinned(5, true);
        let requested = [3, 99, 2, 3, 1, 5];
        for (children, roots, doomed) in [
            (CloseChildren::All, vec![3, 2, 1, 5], vec![1, 2, 3, 4, 5]),
            (CloseChildren::Folded, vec![3, 2, 1, 5], vec![1, 2, 3, 5]),
            (CloseChildren::None, vec![3, 2, 1, 5], vec![1, 2, 3, 5]),
        ] {
            let policy = ClosePolicy {
                children,
                ..ClosePolicy::default()
            };
            assert_eq!(
                tree.close_targets(&requested, policy),
                (roots, doomed.into_iter().collect())
            );
        }
        tree.set_flat(true);
        let policy = ClosePolicy {
            children: CloseChildren::All,
            ..ClosePolicy::default()
        };
        assert_eq!(
            tree.close_targets(&[1, 3], policy),
            (vec![1, 3], HashSet::from([1, 3]))
        );
        assert_eq!(tree.close_targets(&[99], policy), (vec![], HashSet::new()));
    }

    #[test]
    fn panel_selection_includes_folded_descendants_and_excludes_pins() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        tree.set_pinned(5, true);
        tree.collapse_inactive(0, 6);
        let mut selection = TabSelection::default();
        selection.select_panel(&tree, 0);
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(selection.menu_targets(&tree, 1), [1, 2, 3, 4]);
        assert!(!selection.contains(5));
        assert!(!selection.contains(6));
    }

    #[test]
    fn collapse_inactive_preserves_the_active_tabs_ancestor_chain() {
        let mut tree = tree();
        tree.insert(6, 0, Placement::LastChildOf(5));
        tree.collapse_inactive(0, 3);
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn keyboard_navigation_counts_pins_and_visible_rows_and_wraps_in_panel() {
        use TabNavigation::*;
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelStart);
        tree.insert(7, 1, Placement::PanelStart);
        tree.set_pinned(6, true);
        tree.fold(2);
        let pins = tree.pinned();
        assert_eq!(tree.navigate(0, 6, Number(3), pins.clone()), Some(2));
        assert_eq!(tree.navigate(0, 6, Number(8), pins.clone()), None);
        assert_eq!(tree.navigate(0, 6, Last, pins.clone()), Some(5));
        assert_eq!(tree.navigate(0, 5, Next, pins.clone()), Some(6));
        assert_eq!(tree.navigate(0, 6, Previous, pins.clone()), Some(5));
        assert_eq!(tree.navigate(1, 6, Next, pins), Some(7));
    }

    #[test]
    fn unload_successor_skips_the_selection_and_folded_descendants() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelStart);
        tree.fold(2);
        assert_eq!(tree.successor(1, 0, |id| ![1, 2].contains(&id)), Some(4));
        assert_eq!(tree.successor(5, 0, |id| id != 5), Some(4));
        assert_eq!(tree.successor(5, 0, |id| id >= 5), Some(6));
        tree.set_pinned(1, true);
        tree.set_pinned(6, true);
        assert_eq!(tree.successor(1, 0, |id| id != 1), Some(6));
        assert_eq!(tree.successor(1, 0, |id| id != 6), Some(2));
    }

    #[test]
    fn successor_consults_following_visible_tabs_before_earlier_tabs() {
        let mut tree = tree();
        tree.fold(2);
        tree.insert(6, 1, Placement::PanelEnd);
        let visited = std::cell::RefCell::new(Vec::new());
        assert_eq!(
            tree.successor(2, 0, |id| {
                visited.borrow_mut().push(id);
                id == 1
            }),
            Some(1)
        );
        assert_eq!(visited.into_inner(), [4, 5, 1]);
        let visited = std::cell::RefCell::new(Vec::new());
        assert_eq!(
            tree.successor(3, 1, |id| {
                visited.borrow_mut().push(id);
                true
            }),
            Some(6)
        );
        assert_eq!(visited.into_inner(), [6]);
    }

    #[test]
    fn successor_fallback_visits_shown_rows_then_pins_then_visible_tree() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelStart);
        tree.insert(7, 1, Placement::PanelEnd);
        tree.set_pinned(7, true);
        tree.fold(2);
        for flat in [false, true] {
            tree.set_flat(flat);
            let visited = std::cell::RefCell::new(Vec::new());
            assert_eq!(
                tree.successor(999, 0, |id| {
                    visited.borrow_mut().push(id);
                    false
                }),
                None
            );
            let mut expected = vec![1, 2];
            if flat {
                expected.push(3);
            }
            expected.extend([4, 5, 7, 1, 2, 4, 5, 6]);
            assert_eq!(visited.into_inner(), expected);
        }
    }

    #[test]
    fn sort_moves_whole_subtrees_and_sorts_siblings_independently() {
        let mut tree = tree();
        tree.sort_branches(&[1, 2, 4, 5], false, |a, b| b.cmp(&a));
        assert_eq!(ids(&tree), [5, 1, 4, 2, 3]);
        assert_eq!(tree.branch(1), [1, 4, 2, 3]);
        assert_eq!(tree.branch(2), [2, 3]);
    }

    #[test]
    fn flatten_nested_branch_preserves_its_parent_and_frees_folded_rows() {
        let mut tree = tree();
        tree.fold(2);
        tree.flatten(&[2]);
        assert_eq!(tree.branch(2), [2]);
        assert_eq!(tree.branch(1), [1, 2, 3, 4]);
        let levels: Vec<_> = tree.rows(0).iter().map(|row| row.level).collect();
        assert_eq!(levels, [0, 1, 1, 1, 0]);
    }

    #[test]
    fn undo_restores_latest_url_session_and_sibling_position() {
        let mut tree = tree();
        use crate::closed_tabs::{CloseEntry, ClosedTab, ClosedTabs};

        let mut closed = ClosedTabs::default();
        for (id, url, container) in [
            (5, "https://first.example", None),
            (2, "https://second.example", Some("work".into())),
        ] {
            let policy = ClosePolicy {
                children: CloseChildren::None,
                ..ClosePolicy::default()
            };
            let plan = tree.plan_close(id, policy).unwrap();
            closed.push(CloseEntry {
                closed_at: id as i64,
                tabs: vec![ClosedTab {
                    url: url.into(),
                    container,
                    title: "Tab".into(),
                    favicon: None,
                    history: None,
                    position: tree.closed_position(id, &plan.doomed.iter().copied().collect()),
                }],
            });
            tree.remove(plan);
        }
        let latest = &closed.list().next().unwrap().tabs[0];
        assert_eq!(
            (&*latest.url, latest.container.as_deref()),
            ("https://second.example", Some("work"))
        );
        tree.insert(99, latest.position.panel, Placement::PanelEnd);
        tree.restore_position(99, latest.position, None);
        assert_eq!(tree.branch(1), [1, 99, 3, 4]);
        closed.restore(&std::collections::HashMap::from([(2, 99)]));
        assert_eq!(
            closed.list().next().unwrap().tabs[0].url,
            "https://first.example"
        );
        closed.restore(&std::collections::HashMap::from([(5, 100)]));
        assert!(closed.is_empty());
    }

    #[test]
    fn opening_a_branch_folds_peers_but_keeps_the_most_recent_open() {
        let mut tree = tree();
        tree.insert(6, 0, Placement::LastChildOf(5));
        tree.insert(7, 0, Placement::PanelEnd);
        tree.insert(8, 0, Placement::LastChildOf(7));
        tree.insert(9, 1, Placement::PanelEnd);
        tree.insert(10, 1, Placement::LastChildOf(9));
        tree.fold(7);
        tree.activate(6, 1, Expansion::default(), false);
        tree.expand(
            7,
            Expansion {
                auto_fold: true,
                keep_recent: 1,
            },
        );
        assert!(tree.is_hidden(2));
        assert!(!tree.is_hidden(6));
        assert!(!tree.is_hidden(8));
        assert!(!tree.is_hidden(10));
    }

    #[test]
    fn auto_fold_keeps_recent_descendant_activity_and_later_equal_age_branch() {
        let mut tree = tree();
        tree.insert(6, 0, Placement::LastChildOf(5));
        for (root, child) in [(7, 8), (9, 10), (11, 12)] {
            tree.insert(root, 0, Placement::PanelEnd);
            tree.insert(child, 0, Placement::LastChildOf(root));
        }
        tree.fold(7);
        tree.activate(3, 5, Expansion::default(), false);
        tree.expand(
            7,
            Expansion {
                auto_fold: true,
                keep_recent: 2,
            },
        );
        assert_eq!(tree.folded_parents().collect::<Vec<_>>(), [5, 9]);
        assert!(!tree.is_hidden(3));
        assert!(!tree.is_hidden(12));
        assert!(!tree.is_hidden(8));
    }

    #[test]
    fn activation_reveals_hidden_ancestors_and_expands_parent_only_from_outside() {
        let mut tree = tree();
        tree.fold(1);
        tree.fold(2);
        assert!(tree.is_hidden(3));
        tree.activate(3, 5, Expansion::default(), false);
        assert!(!tree.is_hidden(3));
        tree.fold(1);
        tree.activate(1, 3, Expansion::default(), true);
        assert!(tree.is_folded(1));
        tree.activate(1, 5, Expansion::default(), true);
        assert!(!tree.is_folded(1));
    }

    #[test]
    fn flat_mode_shows_folded_descendants_and_restores_their_branch() {
        let mut tree = tree();
        tree.fold(2);
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 2, 4, 5]
        );
        tree.set_flat(true);
        let rows = tree
            .rows(0)
            .into_iter()
            .map(|row| (row.id, row.level, row.is_parent, row.folded));
        assert_eq!(
            rows.collect::<Vec<_>>(),
            [1, 2, 3, 4, 5].map(|id| (id, 0, false, false))
        );
        assert_eq!(
            tree.plan_close(2, ClosePolicy::default()).unwrap().doomed,
            [2]
        );
        assert_eq!(
            tree.session_nodes()
                .find(|node| node.id == 3)
                .unwrap()
                .parent,
            Some(2)
        );
        tree.set_flat(false);
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 2, 4, 5]
        );
        assert_eq!(tree.branch(2), [2, 3]);
    }

    #[test]
    fn depth_limit_flattens_deep_children_on_insert_and_branch_move() {
        let mut tree = tree();
        tree.set_depth_limit(Some(1));
        assert_eq!(tree.parent(3), Some(1));
        tree.insert(6, 0, Placement::LastChildOf(3));
        assert_eq!(tree.parent(6), Some(1));
        tree.insert(7, 0, Placement::LastChildOf(5));
        assert!(tree.move_branch(
            5,
            Drop {
                panel: 0,
                parent: Some(1),
                before: None
            }
        ));
        assert_eq!(tree.branch(1), [1, 2, 3, 6, 4, 5, 7]);
        assert_eq!(tree.parent(7), Some(1));
    }

    #[test]
    fn lowering_depth_limit_keeps_preorder_and_clears_folds_without_children() {
        let mut tree = tree();
        tree.insert(6, 0, Placement::LastChildOf(3));
        tree.insert(7, 0, Placement::LastChildOf(6));
        tree.insert(8, 0, Placement::LastChildOf(5));
        for id in [1, 2, 3, 6] {
            tree.fold(id);
        }
        assert!(tree.set_depth_limit(Some(2)));
        assert_eq!(ids(&tree), [1, 2, 3, 6, 7, 4, 5, 8]);
        assert_eq!([3, 6, 7].map(|id| tree.parent(id)), [Some(2); 3]);
        assert_eq!(tree.parent(4), Some(1));
        assert_eq!(tree.parent(8), Some(5));
        assert_eq!(tree.folded_parents().collect::<Vec<_>>(), [1, 2]);
        assert!(tree.set_depth_limit(Some(0)));
        assert!(tree.ordered_ids().all(|id| tree.parent(id).is_none()));
        assert!(tree.folded_parents().next().is_none());
    }

    #[test]
    fn all_children_close_and_warning_policies_distinguish_visible_from_hidden() {
        let mut tree = tree();
        let policy = ClosePolicy {
            children: CloseChildren::All,
            ..ClosePolicy::default()
        };
        let plan = tree.plan_close(1, policy).unwrap();
        assert_eq!(plan.doomed, [1, 2, 3, 4]);
        assert!(plan.requires_confirmation(CloseWarning::Any));
        assert!(!plan.requires_confirmation(CloseWarning::Hidden));
        tree.fold(2);
        let plan = tree.plan_close(1, policy).unwrap();
        assert!(plan.requires_confirmation(CloseWarning::Hidden));
        assert!(!plan.requires_confirmation(CloseWarning::None));
    }

    #[test]
    fn recent_panel_tabs_follow_current_panel_membership_and_activation_order() {
        let mut tree = TabTree::new();
        for id in 1..=50 {
            tree.insert(id, if id <= 4 { 1 } else { 0 }, Placement::PanelEnd);
            tree.activate(id, 0, Expansion::default(), false);
        }
        tree.set_pinned(3, true);
        tree.move_to_panel(2, 0, false);
        tree.move_to_panel(20, 1, false);
        tree.activate(1, 20, Expansion::default(), false);
        assert_eq!(tree.recent_in_panel(1).collect::<Vec<_>>(), [1, 20, 4, 3]);
        assert!(tree.recent_in_panel(2).next().is_none());
    }

    #[test]
    fn closing_branch_prunes_only_its_tabs_from_recent_history() {
        let mut tree = tree();
        tree.insert(6, 0, Placement::PanelEnd);
        for id in [5, 1, 3, 6, 2, 4, 5] {
            tree.activate(id, id, Expansion::default(), false);
        }
        let policy = ClosePolicy {
            children: CloseChildren::All,
            ..ClosePolicy::default()
        };
        let plan = tree.plan_close(1, policy).unwrap();
        assert_eq!(tree.remove(plan), [1, 2, 3, 4]);
        assert_eq!(tree.recent_in_panel(0).collect::<Vec<_>>(), [5, 6]);
        let plan = tree.plan_close(5, policy).unwrap();
        assert_eq!(tree.remove(plan), [5]);
        assert_eq!(tree.recent_in_panel(0).collect::<Vec<_>>(), [6]);
        // A tab inserted again with a closed tab's ID starts without its old recency.
        tree.insert(1, 0, Placement::PanelEnd);
        assert_eq!(tree.recent_in_panel(0).collect::<Vec<_>>(), [6]);
    }

    #[test]
    fn close_warning_detects_folds_above_and_inside_removal_range() {
        let mut tree = tree();
        let all = ClosePolicy {
            children: CloseChildren::All,
            ..Default::default()
        };
        tree.fold(1);
        let plan = tree.plan_close(2, all).unwrap();
        assert_eq!(plan.doomed, [2, 3]);
        assert!(plan.requires_confirmation(CloseWarning::Hidden));
        tree.set_folded(1, false);
        tree.fold(2);
        assert!(
            tree.plan_close(1, all)
                .unwrap()
                .requires_confirmation(CloseWarning::Hidden)
        );
        assert!(
            !tree
                .plan_close(4, all)
                .unwrap()
                .requires_confirmation(CloseWarning::Hidden)
        );
        tree.set_flat(true);
        let plan = tree.plan_close(1, all).unwrap();
        assert_eq!(plan.doomed, [1]);
        assert!(!plan.requires_confirmation(CloseWarning::Hidden));
    }

    #[test]
    fn promotion_and_group_replacement_preserve_child_branches() {
        let mut tree = tree();
        tree.replace_parent(1, 9);
        assert_eq!(tree.branch(9), [9, 2, 3, 4]);
        assert_eq!(tree.parent(2), Some(9));
        let policy = ClosePolicy {
            promote_first_child: true,
            ..ClosePolicy::default()
        };
        let plan = tree.plan_close(9, policy).unwrap();
        tree.remove(plan);
        assert_eq!(tree.rows(0).first().unwrap().id, 2);
        assert_eq!(tree.parent(2), None);
        assert_eq!(tree.parent(4), Some(2));
        assert_eq!(tree.branch(2), [2, 3, 4]);
    }

    fn close_successor(tree: &TabTree, id: TabId, policy: ClosePolicy) -> Option<TabId> {
        let doomed = tree
            .plan_close(id, policy)
            .unwrap()
            .doomed
            .into_iter()
            .collect();
        tree.close_successor_for(id, &doomed, policy, |_| true, None)
    }

    #[test]
    fn directional_close_successor_distinguishes_forward_and_backward_hidden_rows() {
        let mut tree = tree();
        tree.fold(2);
        let policy = ClosePolicy {
            include_hidden: true,
            ..Default::default()
        };
        let doomed = std::collections::HashSet::from([2]);
        assert_eq!(
            tree.close_successor_for(2, &doomed, policy, |_| true, None),
            Some(3)
        );
        let doomed = std::collections::HashSet::from([4]);
        assert_eq!(
            tree.close_successor_for(
                4,
                &doomed,
                ClosePolicy {
                    successor: Successor::Previous,
                    ..policy
                },
                |_| true,
                None
            ),
            Some(2)
        );
        tree.set_flat(true);
        assert_eq!(
            tree.close_successor_for(
                4,
                &doomed,
                ClosePolicy {
                    successor: Successor::Previous,
                    ..policy
                },
                |_| true,
                None
            ),
            Some(3)
        );
    }

    #[test]
    fn recent_close_successor_skips_many_unavailable_and_hidden_tabs_in_activation_order() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 1, Placement::PanelEnd);
        tree.insert(4, 0, Placement::PanelEnd);
        for id in 1..=50 {
            if id > 4 {
                tree.insert(id, 0, Placement::PanelEnd);
            }
            tree.activate(id, 0, Expansion::default(), false);
        }
        tree.fold(1);
        let policy = ClosePolicy {
            successor: Successor::RecentlyActive,
            ..Default::default()
        };
        let doomed = std::collections::HashSet::from([50, 4]);
        assert_eq!(
            tree.close_successor_for(50, &doomed, policy, |id| id < 5, None),
            Some(1)
        );
        assert_eq!(
            tree.close_successor_for(
                50,
                &doomed,
                ClosePolicy {
                    include_hidden: true,
                    ..policy
                },
                |id| id < 5,
                None
            ),
            Some(2)
        );
        assert_eq!(
            tree.close_successor_for(
                50,
                &doomed,
                ClosePolicy {
                    global_history: true,
                    ..policy
                },
                |id| id < 5,
                None
            ),
            Some(3)
        );
    }

    #[test]
    fn close_succession_uses_direction_and_optional_global_activation_history() {
        let mut tree = tree();
        tree.insert(10, 1, Placement::PanelEnd);
        tree.insert(11, 0, Placement::PanelEnd);
        tree.activate(1, 5, Expansion::default(), false);
        tree.activate(10, 1, Expansion::default(), false);
        tree.activate(5, 10, Expansion::default(), false);
        let successor = |policy| close_successor(&tree, 5, policy);
        let recent = ClosePolicy {
            successor: Successor::RecentlyActive,
            ..ClosePolicy::default()
        };
        assert_eq!(successor(recent), Some(1));
        assert_eq!(
            successor(ClosePolicy {
                global_history: true,
                ..recent
            }),
            Some(10)
        );
        assert_eq!(
            successor(ClosePolicy {
                global_history: true,
                stay_in_panel: true,
                ..recent
            }),
            Some(1)
        );
        assert_eq!(
            successor(ClosePolicy {
                successor: Successor::Previous,
                ..recent
            }),
            Some(4)
        );
        assert_eq!(
            successor(ClosePolicy {
                successor: Successor::Native,
                ..recent
            }),
            Some(11)
        );
    }

    #[test]
    fn next_close_prefers_loaded_parent_branch_over_adjacent_unrelated_tabs() {
        let tree = tree();
        let doomed = HashSet::from([3, 4]);
        let calls = std::cell::RefCell::new(Vec::new());
        let loaded = |id| {
            calls.borrow_mut().push(id);
            id != 2
        };
        assert_eq!(
            tree.close_successor_for(4, &doomed, ClosePolicy::default(), loaded, None),
            Some(1)
        );
        assert_eq!(calls.into_inner(), [5, 2, 1]);
        assert_eq!(
            tree.close_successor_for(
                3,
                &HashSet::from([1, 2, 3, 4]),
                ClosePolicy::default(),
                |_| true,
                None
            ),
            Some(5)
        );
    }

    #[test]
    fn close_successor_excludes_the_batch_and_prefers_eligible_loaded_tabs() {
        let mut tree = tree();
        tree.insert(6, 0, Placement::PanelEnd);
        tree.insert(7, 0, Placement::PanelEnd);
        let doomed = HashSet::from([4, 5]);
        let policy = ClosePolicy::default();
        assert_eq!(
            tree.close_successor_for(5, &doomed, policy, |_| true, None),
            Some(6)
        );
        assert_eq!(
            tree.close_successor_for(5, &doomed, policy, |id| id != 6, None),
            Some(7)
        );
    }

    #[test]
    fn close_stays_with_an_unloaded_tab_before_using_the_previous_panel() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(3, 1, Placement::PanelEnd);
        tree.insert(4, 1, Placement::PanelEnd);
        let doomed = HashSet::from([1]);
        let choose = |stay_in_panel| {
            tree.close_successor_for(
                1,
                &doomed,
                ClosePolicy {
                    stay_in_panel,
                    ..ClosePolicy::default()
                },
                |id| id != 2,
                Some(4),
            )
        };
        assert_eq!(choose(true), Some(2));
        assert_eq!(choose(false), Some(4));
    }

    #[test]
    fn previous_close_prefers_visible_tabs_even_when_hidden_tabs_are_allowed() {
        let mut tree = tree();
        tree.fold(1);
        let policy = ClosePolicy {
            successor: Successor::Previous,
            include_hidden: true,
            ..ClosePolicy::default()
        };
        assert_eq!(close_successor(&tree, 5, policy), Some(1));
    }

    #[test]
    fn skip_hidden_can_include_folded_children_or_keep_selection_in_panel() {
        let mut tree = tree();
        tree.fold(1);
        tree.insert(10, 1, Placement::PanelEnd);
        let policy = ClosePolicy {
            children: CloseChildren::None,
            ..ClosePolicy::default()
        };
        let after_root = |policy| close_successor(&tree, 1, policy);
        assert_eq!(after_root(policy), Some(5));
        assert_eq!(
            after_root(ClosePolicy {
                include_hidden: true,
                ..policy
            }),
            Some(2)
        );
        let end = tree.plan_close(5, policy).unwrap();
        tree.remove(end);
        assert_eq!(close_successor(&tree, 1, policy), Some(10));
        assert_eq!(
            close_successor(
                &tree,
                1,
                ClosePolicy {
                    stay_in_panel: true,
                    ..policy
                }
            ),
            Some(2)
        );
    }

    #[test]
    fn dropping_on_a_panel_uses_its_requested_edge_and_preserves_the_branch() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        tree.insert(7, 1, Placement::LastChildOf(6));
        tree.move_to_panel(1, 1, true);
        assert_eq!(
            tree.rows(1).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 2, 3, 4, 6, 7]
        );
        tree.move_to_panel(1, 1, false);
        assert_eq!(
            tree.rows(1).iter().map(|row| row.id).collect::<Vec<_>>(),
            [6, 7, 1, 2, 3, 4]
        );
        assert_eq!(tree.branch(1), [1, 2, 3, 4]);
        assert_eq!(tree.rows(0).first().unwrap().id, 5);
    }

    #[test]
    fn new_first_child_and_before_sibling_preserve_preorder() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::FirstChildOf(1));
        tree.insert(5, 0, Placement::BeforeOpener(2));
        assert_eq!(tree.branch(1), [1, 4, 5, 2, 3]);
        assert_eq!(tree.branch(2), [2, 3]);
        assert_eq!(
            tree.rows(0).iter().map(|row| row.level).collect::<Vec<_>>(),
            [0, 1, 1, 1, 2]
        );
    }

    #[test]
    fn insert_placement_rules_keep_branch_order() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::AfterOpenerBranch(2));
        tree.insert(5, 0, Placement::PanelStart);
        tree.insert(6, 1, Placement::AfterOpenerBranch(2));
        assert_eq!(ids(&tree), vec![5, 1, 2, 3, 4, 6]);
        assert_eq!(tree.branch(1), vec![1, 2, 3, 4]);
        assert_eq!(tree.nodes[4].parent, Some(1));
        assert_eq!(tree.nodes[5].parent, None);
    }

    #[test]
    fn insert_with_ineligible_opener_starts_panel() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        tree.insert(2, 1, Placement::PanelStart);
        tree.insert(3, 1, Placement::PanelEnd);
        tree.set_pinned(3, true);
        for (id, placement) in [
            (4, Placement::LastChildOf(99)),
            (5, Placement::AfterOpenerBranch(99)),
            (6, Placement::LastChildOf(1)),
            (7, Placement::AfterOpenerBranch(1)),
            (8, Placement::LastChildOf(3)),
            (9, Placement::AfterOpenerBranch(3)),
        ] {
            tree.insert(id, 1, placement);
        }
        assert_eq!(
            tree.rows(1)
                .iter()
                .map(|row| (row.id, row.level))
                .collect::<Vec<_>>(),
            vec![(9, 0), (8, 0), (7, 0), (6, 0), (5, 0), (4, 0), (2, 0)]
        );
        tree.insert(10, 1, Placement::PanelEnd);
        assert_eq!(tree.rows(1).last().unwrap().id, 10);
    }

    #[test]
    fn remove_folded_branch_and_outdent_unfolded_children() {
        let mut folded = tree();
        folded.fold(1);
        let plan = folded.plan_close(1, ClosePolicy::default()).unwrap();
        assert_eq!(plan.doomed, vec![1, 2, 3, 4]);
        assert_eq!(folded.remove(plan), vec![1, 2, 3, 4]);
        assert_eq!(ids(&folded), vec![5]);

        let mut unfolded = tree();
        let plan = unfolded.plan_close(1, ClosePolicy::default()).unwrap();
        assert_eq!(plan.doomed, vec![1]);
        assert_eq!(unfolded.remove(plan), vec![1]);
        assert_eq!(ids(&unfolded), vec![2, 3, 4, 5]);
        assert_eq!(
            unfolded
                .rows(0)
                .iter()
                .map(|row| (row.id, row.level))
                .collect::<Vec<_>>(),
            vec![(2, 0), (3, 1), (4, 0), (5, 0)]
        );
    }

    #[test]
    fn remove_folded_parent_without_closing_children() {
        let mut tree = tree();
        tree.fold(1);
        let plan = tree
            .plan_close(
                1,
                ClosePolicy {
                    children: CloseChildren::None,
                    ..ClosePolicy::default()
                },
            )
            .unwrap();
        assert_eq!(plan.doomed, vec![1]);
        assert_eq!(tree.remove(plan), vec![1]);
        assert_eq!(
            tree.rows(0)
                .iter()
                .map(|row| (row.id, row.level))
                .collect::<Vec<_>>(),
            vec![(2, 0), (3, 1), (4, 0), (5, 0)]
        );
    }

    #[test]
    fn next_active_stays_in_panel_and_skips_folded_descendants() {
        let mut tree = tree();
        tree.fold(1);
        tree.insert(10, 1, Placement::PanelStart);
        assert_eq!(close_successor(&tree, 1, ClosePolicy::default()), Some(5));
        assert_eq!(
            close_successor(
                &tree,
                1,
                ClosePolicy {
                    children: CloseChildren::None,
                    ..ClosePolicy::default()
                }
            ),
            Some(5)
        );
        assert_eq!(close_successor(&tree, 5, ClosePolicy::default()), Some(1));
        assert_eq!(close_successor(&tree, 10, ClosePolicy::default()), Some(5));
        tree.fold(2);
        assert_eq!(close_successor(&tree, 2, ClosePolicy::default()), Some(1));
    }

    #[test]
    fn next_active_pinned_prefers_right_then_left_across_panels() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        tree.set_pinned(1, true);
        assert_eq!(close_successor(&tree, 1, ClosePolicy::default()), Some(2));
        tree.set_pinned(6, true);
        tree.set_pinned(5, true);
        assert_eq!(close_successor(&tree, 1, ClosePolicy::default()), Some(6));
        assert_eq!(close_successor(&tree, 6, ClosePolicy::default()), Some(5));
        assert_eq!(close_successor(&tree, 5, ClosePolicy::default()), Some(6));
    }

    #[test]
    fn moving_last_child_to_another_panel_does_not_hide_future_children() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.fold(1);
        assert!(tree.move_single_tab_to_panel_end(2, 1));
        tree.insert(3, 0, Placement::LastChildOf(1));
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [1, 3]
        );
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.fold(1);
        assert!(tree.move_single_tab_to_panel_end(3, 1));
        assert!(tree.is_folded(1));
        assert_eq!(tree.branch(1), [1, 4]);
    }

    #[test]
    fn moving_one_tab_keeps_its_children_in_the_source_panel() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 1, Placement::PanelStart);
        tree.fold(1);
        assert!(tree.move_single_tab_to_panel_end(1, 1));
        let placement = |tree: &TabTree, panel| {
            tree.rows(panel)
                .iter()
                .map(|row| (row.id, row.level))
                .collect::<Vec<_>>()
        };
        assert_eq!(placement(&tree, 0), [(2, 0), (3, 1)]);
        assert_eq!(placement(&tree, 1), [(4, 0), (1, 0)]);
        assert!(!tree.move_single_tab_to_panel_end(1, 1));
        tree.set_pinned(1, true);
        assert!(tree.move_single_tab_to_panel_end(1, 0));
        assert!(!tree.is_pinned(1));
        assert_eq!(placement(&tree, 0), [(2, 0), (3, 1), (1, 0)]);
    }

    #[test]
    fn rows_hide_folded_descendants_and_report_branch_lengths() {
        let mut tree = tree();
        assert_eq!(
            tree.rows(0)
                .iter()
                .map(|row| (row.id, row.level, row.branch_len))
                .collect::<Vec<_>>(),
            vec![(1, 0, 3), (2, 1, 1), (3, 2, 0), (4, 1, 0), (5, 0, 0)]
        );
        tree.fold(1);
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![1, 5]
        );
    }

    #[test]
    fn rows_keep_nested_folds_and_other_panels_separate() {
        let mut tree = tree();
        tree.fold(2);
        tree.fold(1);
        tree.set_pinned(5, true);
        tree.insert(6, 1, Placement::PanelEnd);
        assert_eq!(
            tree.rows(0),
            vec![Row {
                panel: 0,
                id: 1,
                level: 0,
                is_parent: true,
                folded: true,
                branch_len: 3
            }]
        );
        assert_eq!(
            tree.rows(1).iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![6]
        );
        tree.expand(1, Expansion::default());
        assert_eq!(
            tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            vec![1, 2, 4]
        );
    }

    #[test]
    fn pinning_outdents_children_and_unpinning_starts_panel() {
        let mut tree = tree();
        tree.set_pinned(2, true);
        assert_eq!(tree.pinned(), vec![2]);
        assert_eq!(
            tree.count(0),
            4,
            "pinned tabs are not counted in their panel"
        );
        assert_eq!(
            tree.rows(0)
                .iter()
                .map(|row| (row.id, row.level))
                .collect::<Vec<_>>(),
            vec![(1, 0), (3, 1), (4, 1), (5, 0)]
        );
        tree.set_pinned(2, false);
        assert_eq!(tree.pinned(), Vec::<TabId>::new());
        assert_eq!(ids(&tree), vec![2, 1, 3, 4, 5]);
        assert_eq!(tree.count(0), 5);
    }

    #[test]
    fn move_branch_before_inside_after_and_across_panels() {
        let mut before = tree();
        assert!(before.move_branch(
            5,
            Drop {
                panel: 0,
                parent: None,
                before: Some(1)
            }
        ));
        assert_eq!(ids(&before), vec![5, 1, 2, 3, 4]);

        let mut inside = tree();
        assert!(inside.move_branch(
            5,
            Drop {
                panel: 0,
                parent: Some(2),
                before: None
            }
        ));
        assert_eq!(inside.branch(2), vec![2, 3, 5]);

        let mut after = tree();
        assert!(after.move_branch(
            4,
            Drop {
                panel: 0,
                parent: Some(1),
                before: Some(2)
            }
        ));
        assert_eq!(after.branch(1), vec![1, 4, 2, 3]);

        assert!(!after.move_branch(
            1,
            Drop {
                panel: 0,
                parent: Some(2),
                before: None
            }
        ));
        assert!(after.move_branch(
            2,
            Drop {
                panel: 1,
                parent: None,
                before: None
            }
        ));
        assert_eq!(after.branch(2), vec![2, 3]);
        assert_eq!(after.nodes[after.index(3).unwrap()].panel, 1);
    }

    #[test]
    fn invalid_drop_leaves_branch_unchanged() {
        let mut tree = tree();
        tree.insert(6, 1, Placement::PanelEnd);
        let original = tree.clone();
        for (parent, before) in [
            (Some(2), None),
            (None, Some(2)),
            (Some(3), None),
            (None, Some(3)),
            (Some(99), None),
            (Some(6), None),
            (None, Some(4)),
            (None, Some(99)),
        ] {
            assert!(!tree.move_branch(
                2,
                Drop {
                    panel: 0,
                    parent,
                    before
                }
            ));
            assert_eq!(tree, original);
        }
    }

    #[test]
    fn drop_target_resolves_first_child_sibling_outdent_end_and_inside() {
        let rows = drop_rows(&[(1, 0), (2, 1), (3, 1), (4, 0)]);
        assert_eq!(
            drop_target(&rows, 2, Zone::Before, 0),
            Drop {
                panel: 7,
                parent: Some(1),
                before: Some(3)
            }
        );
        assert_eq!(
            drop_target(&rows, 0, Zone::After, 0),
            Drop {
                panel: 7,
                parent: Some(1),
                before: Some(2)
            }
        );
        assert_eq!(
            drop_target(&rows, 2, Zone::After, 0),
            Drop {
                panel: 7,
                parent: Some(1),
                before: Some(4)
            }
        );
        assert_eq!(
            drop_target(&rows, 2, Zone::After, -1),
            Drop {
                panel: 7,
                parent: None,
                before: Some(4)
            }
        );
        assert_eq!(
            drop_target(&rows, 3, Zone::After, 0),
            Drop {
                panel: 7,
                parent: None,
                before: None
            }
        );
        assert_eq!(
            drop_target(&rows, 0, Zone::Inside, 0),
            Drop {
                panel: 7,
                parent: Some(1),
                before: None
            }
        );
    }

    #[test]
    fn drop_after_last_child_can_outdent() {
        let rows = drop_rows(&[(1, 0), (2, 1)]);
        assert_eq!(
            drop_target(&rows, 1, Zone::After, 1),
            Drop {
                panel: 7,
                parent: Some(1),
                before: None
            }
        );
        assert_eq!(
            drop_target(&rows, 1, Zone::After, -1),
            Drop {
                panel: 7,
                parent: None,
                before: None
            }
        );
    }

    #[test]
    fn drop_before_a_row_uses_the_gap_above_it() {
        // 0 (top) > 1 (child); 2 (top). Tab id 0 is a real tab.
        let mut tree = TabTree::new();
        tree.insert(0, 0, Placement::PanelStart);
        tree.insert(1, 0, Placement::LastChildOf(0));
        tree.insert(2, 0, Placement::AfterOpenerBranch(0));
        let rows = tree.rows(0);
        // Before row 1 (the child): first child of 0.
        assert_eq!(
            drop_target(&rows, 1, Zone::Before, 0),
            Drop {
                panel: 0,
                parent: Some(0),
                before: Some(1)
            }
        );
        // Before row 2 (top level, previous row is a child): stays at the
        // child's level unless the pointer moved left.
        assert_eq!(
            drop_target(&rows, 2, Zone::Before, 0),
            Drop {
                panel: 0,
                parent: Some(0),
                before: Some(2)
            }
        );
        assert_eq!(
            drop_target(&rows, 2, Zone::Before, -1),
            Drop {
                panel: 0,
                parent: None,
                before: Some(2)
            }
        );
        // Row 2's parent is none, so tab 1 (not 0) must not be taken as its parent.
        assert_eq!(
            drop_target(&rows, 0, Zone::Before, 0),
            Drop {
                panel: 0,
                parent: None,
                before: Some(0)
            }
        );
    }
}
