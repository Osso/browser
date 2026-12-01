//! In-memory close stack shared by Recently Closed and tab-menu Undo.
//!
//! Record one entry before removing its tree nodes. `list` is newest first;
//! Undo can use `list().next()` and restore its whole remaining entry. `pop`
//! removes the newest entry; `restore` removes particular rows after reopening
//! them successfully and updates any stored references to their new tab IDs.

use std::collections::HashMap;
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
        let depth = self.tabs[start].position.depth;
        match scope {
            RestoreScope::Entry => &self.tabs,
            RestoreScope::Tab => &self.tabs[start..=start],
            RestoreScope::Branch => {
                let count = self.tabs[start + 1..]
                    .iter()
                    .take_while(|tab| tab.position.depth > depth)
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

    pub fn pop(&mut self) -> Option<CloseEntry> {
        self.0.pop()
    }

    pub fn list(&self) -> impl Iterator<Item = &CloseEntry> {
        self.0.iter().rev()
    }

    pub fn restore(&mut self, replacements: &HashMap<TabId, TabId>) {
        if self.list().next().is_some_and(|entry| {
            entry
                .tabs
                .iter()
                .all(|tab| replacements.contains_key(&tab.position.id))
        }) {
            self.pop();
        }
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
    use super::*;
    use crate::tabs::{Placement, TabTree};

    #[test]
    fn restores_a_folded_branch_between_its_original_siblings() {
        let mut tree = TabTree::new();
        tree.insert(10, 2, Placement::PanelEnd);
        tree.insert(20, 2, Placement::PanelEnd);
        tree.insert(21, 2, Placement::LastChildOf(20));
        tree.insert(30, 2, Placement::PanelEnd);
        tree.toggle_fold(20);
        let plan = tree.plan_close(20, true).unwrap();
        let mut stack = ClosedTabs::default();
        let tabs = plan
            .doomed
            .iter()
            .map(|&id| ClosedTab {
                position: tree.closed_position(id, &plan),
                title: format!("Tab {id}").into(),
                url: format!("https://notes.test/{id}"),
                container: Some(format!("session-{id}")),
                favicon: None,
            })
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
