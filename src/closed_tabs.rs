//! In-memory close stack shared by Recently Closed and tab-menu Undo.
//!
//! Record one entry before removing its tree nodes. `list` is newest first;
//! Undo restores the newest remaining entry. `restore` removes only rows
//! that reopened successfully and updates saved anchors to their new tab IDs.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{Image, SharedString};

use crate::containers::ContainerId;
use crate::engine::TabId;
use crate::tabs::ClosedPosition;

#[derive(Clone)]
pub struct ClosedTab {
    pub position: ClosedPosition,
    pub title: SharedString,
    pub url: String,
    pub container: Option<ContainerId>,
    pub favicon: Option<Arc<Image>>,
    pub history: Option<String>,
}

pub struct CloseEntry {
    pub closed_at: i64,
    pub tabs: Vec<ClosedTab>,
}

#[derive(Clone, Copy)]
pub enum RestoreScope {
    Tab,
    Branch,
    Entry,
}

impl CloseEntry {
    /// Returns a row and, if requested, the still-closed descendants in tree order.
    pub fn selection(&self, id: TabId, scope: RestoreScope) -> &[ClosedTab] {
        let Some(start) = self.tabs.iter().position(|tab| tab.position.id == id) else {
            return &[];
        };
        let root = &self.tabs[start].position;
        match scope {
            RestoreScope::Entry => &self.tabs,
            RestoreScope::Tab => &self.tabs[start..=start],
            RestoreScope::Branch => {
                let count = self.tabs[start + 1..]
                    .iter()
                    .take_while(|tab| tab.position.is_descendant_of(root))
                    .count();
                &self.tabs[start..=start + count]
            }
        }
    }
}

#[derive(Default)]
pub struct ClosedTabs(Vec<CloseEntry>);

impl ClosedTabs {
    pub fn push(&mut self, entry: CloseEntry) {
        self.0.push(entry);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn list(&self) -> impl Iterator<Item = &CloseEntry> {
        self.0.iter().rev()
    }

    pub fn snapshots_for_ids(&self, ids: &[TabId]) -> Vec<ClosedTab> {
        let ids: HashSet<_> = ids.iter().copied().collect();
        self.list()
            .flat_map(|entry| &entry.tabs)
            .filter(|tab| ids.contains(&tab.position.id))
            .cloned()
            .collect()
    }

    pub fn restore(&mut self, replacements: &HashMap<TabId, TabId>) {
        for entry in &mut self.0 {
            entry.tabs.retain_mut(|tab| {
                tab.position.remap_anchors(replacements);
                !replacements.contains_key(&tab.position.id)
            });
        }
        self.0.retain(|entry| !entry.tabs.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::{CloseEntry, ClosedTab, ClosedTabs, RestoreScope};
    use crate::engine::TabId;
    use crate::tabs::{ClosePolicy, Placement, TabTree};

    #[test]
    fn restoring_part_of_a_close_keeps_the_remaining_sibling_anchors() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30] {
            tree.insert(id, 2, Placement::PanelEnd);
        }
        let doomed = HashSet::from([10, 20]);
        let tabs = [10, 20]
            .into_iter()
            .map(|id| snapshot(&tree, id, &doomed))
            .collect();
        let mut stack = ClosedTabs::default();
        stack.push(CloseEntry {
            closed_at: 1000,
            tabs,
        });
        for id in [20, 10] {
            let plan = tree.plan_close(id, ClosePolicy::default()).unwrap();
            tree.remove(plan);
        }
        for (old, new) in [(20, 200), (10, 100)] {
            let selected = stack.snapshots_for_ids(&[old]);
            assert_eq!(selected.len(), 1);
            let position = selected[0].position;
            tree.insert(new, position.panel, Placement::PanelEnd);
            tree.restore_position(new, position, None);
            stack.restore(&HashMap::from([(old, new)]));
        }
        assert_eq!(tree.ids().collect::<Vec<_>>(), [100, 200, 30]);
        assert!(stack.is_empty());
    }

    fn snapshot(tree: &TabTree, id: TabId, doomed: &HashSet<TabId>) -> ClosedTab {
        ClosedTab {
            position: tree.closed_position(id, doomed),
            title: format!("Tab {id}").into(),
            url: format!("https://notes.test/{id}"),
            container: Some(format!("session-{id}")),
            favicon: None,
            history: Some(format!("history-{id}")),
        }
    }

    #[test]
    fn restores_a_folded_branch_between_its_original_siblings() {
        let mut tree = TabTree::new();
        tree.insert(10, 2, Placement::PanelEnd);
        tree.insert(20, 2, Placement::PanelEnd);
        tree.insert(21, 2, Placement::LastChildOf(20));
        tree.insert(30, 2, Placement::PanelEnd);
        tree.fold(20);
        let plan = tree.plan_close(20, ClosePolicy::default()).unwrap();
        let doomed = plan.doomed.iter().copied().collect();
        let mut stack = ClosedTabs::default();
        let tabs = plan
            .doomed
            .iter()
            .map(|&id| snapshot(&tree, id, &doomed))
            .collect();
        stack.push(CloseEntry {
            closed_at: 1000,
            tabs,
        });
        tree.remove(plan);
        let ids = HashMap::from([(20, 40), (21, 41)]);
        let entry = stack.list().next().unwrap();
        assert_eq!(entry.selection(20, RestoreScope::Tab).len(), 1);
        let branch = entry.selection(20, RestoreScope::Branch);
        assert_eq!(branch[1].container.as_deref(), Some("session-21"));
        for tab in branch {
            let mut position = tab.position;
            let id = ids[&position.id];
            position.remap_anchors(&ids);
            tree.insert(id, position.panel, Placement::PanelEnd);
            tree.restore_position(id, position, None);
        }
        tree.set_folded(40, branch[0].position.folded);
        assert_eq!(tree.branch(40), [40, 41]);
        let rows = tree.rows(2);
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            [10, 40, 30]
        );
        assert!(rows[1].folded);
        stack.restore(&ids);
        assert!(stack.list().next().is_none());
    }
}
