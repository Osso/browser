//! In-memory close stack shared by Recently Closed and tab-menu Undo.
//!
//! Record one entry before removing its tree nodes. `list` is newest first;
//! Undo restores the newest remaining entry. `restore` removes only rows
//! that reopened successfully and updates saved anchors to their new tab IDs.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{Image, SharedString};

use crate::containers::{ContainerId, Containers};
use crate::engine::TabId;
use crate::tabs::ClosedPosition;

#[derive(Clone)]
pub struct ClosedTab {
    pub position: ClosedPosition,
    pub title: SharedString,
    /// The title that the user gave.
    pub custom_title: Option<SharedString>,
    pub url: String,
    pub container: Option<ContainerId>,
    pub favicon: Option<Arc<Image>>,
    pub history: Option<String>,
    pub session_storage: Option<String>,
}

impl ClosedTab {
    /// As after a restart, a tab whose container the user removed opens without one.
    pub fn leave_missing_container(&mut self, containers: &Containers) {
        let id = self.container.as_deref();
        if id.is_some_and(|id| containers.find(id).is_none()) {
            self.container = None;
            self.history = None;
            self.session_storage = None;
        }
    }
}

pub struct CloseEntry {
    #[cfg(any(feature = "panels", test))]
    pub closed_at: i64,
    pub tabs: Vec<ClosedTab>,
}

#[derive(Clone, Copy)]
pub enum RestoreScope {
    Tab,
    #[cfg(any(test, feature = "panels"))]
    Branch,
    Entry,
}

impl CloseEntry {
    /// Returns a row and, if requested, the still-closed descendants in tree order.
    pub fn selection(&self, id: TabId, scope: RestoreScope) -> &[ClosedTab] {
        let Some(start) = self.tabs.iter().position(|tab| tab.position.id == id) else {
            return &[];
        };
        #[cfg(any(test, feature = "panels"))]
        let root = &self.tabs[start].position;
        match scope {
            RestoreScope::Entry => &self.tabs,
            RestoreScope::Tab => &self.tabs[start..=start],
            #[cfg(any(test, feature = "panels"))]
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
            // Reopened tabs receive new IDs, so each requested ID can match once.
            .take(ids.len())
            .cloned()
            .collect()
    }

    pub fn restore(&mut self, replacements: &HashMap<TabId, TabId>) {
        for entry in &mut self.0 {
            entry.tabs.retain_mut(|tab| {
                if replacements.contains_key(&tab.position.id) {
                    return false;
                }
                tab.position.remap_anchors(replacements);
                true
            });
        }
        self.0.retain(|entry| !entry.tabs.is_empty());
    }
}

#[cfg(test)]
mod invariant_fuzz;

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::{CloseEntry, ClosedTab, ClosedTabs, RestoreScope};
    use crate::containers::Containers;
    use crate::tabs::{ClosePolicy, ClosedPosition, Placement, TabTree};

    #[test]
    fn restoring_part_of_a_close_keeps_the_remaining_sibling_anchors() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30] {
            tree.insert(id, 2, Placement::PanelEnd);
        }
        let doomed = HashSet::from([10, 20]);
        let tabs = tree
            .closed_positions_in_tree_order(&doomed)
            .map(snapshot)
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

    #[test]
    fn restoring_a_newer_close_updates_anchors_in_an_older_entry() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let mut stack = ClosedTabs::default();
        for (closed_at, id) in [(1000, 10), (2000, 20)] {
            let position = tree.closed_position(id, &HashSet::from([id]));
            stack.push(CloseEntry {
                closed_at,
                tabs: vec![snapshot(position)],
            });
            tree.remove(tree.plan_close(id, ClosePolicy::default()).unwrap());
        }
        assert!(!stack.is_empty());
        for (old, new) in [(20, 200), (10, 100)] {
            let position = stack.snapshots_for_ids(&[old])[0].position;
            tree.insert(new, position.panel, Placement::PanelEnd);
            tree.restore_position(new, position, None);
            stack.restore(&HashMap::from([(old, new)]));
        }

        assert_eq!(tree.panel_tab_ids(0, false), [100, 200, 30]);
        assert!(stack.is_empty());
    }

    #[test]
    fn branch_restore_takes_descendants_but_not_the_next_closed_sibling() {
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::LastChildOf(10));
        tree.insert(20, 0, Placement::PanelEnd);
        let doomed = HashSet::from([10, 11, 20]);
        let entry = CloseEntry {
            closed_at: 1000,
            tabs: tree
                .closed_positions_in_tree_order(&doomed)
                .map(snapshot)
                .collect(),
        };
        let ids = |id| {
            entry
                .selection(id, RestoreScope::Branch)
                .iter()
                .map(|tab| tab.position.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(10), [10, 11]);
        assert_eq!(ids(11), [11]);
        let entry_ids: Vec<_> = entry
            .selection(11, RestoreScope::Entry)
            .iter()
            .map(|tab| tab.position.id)
            .collect();
        assert_eq!(entry_ids, [10, 11, 20]);
        assert!(entry.selection(99, RestoreScope::Entry).is_empty());
    }

    #[test]
    fn notice_snapshots_follow_close_order_not_request_order() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30, 40, 50] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let mut stack = ClosedTabs::default();
        for (closed_at, ids) in [(1000, [10, 20]), (2000, [30, 40])] {
            let doomed = HashSet::from(ids);
            stack.push(CloseEntry {
                closed_at,
                tabs: tree
                    .closed_positions_in_tree_order(&doomed)
                    .map(snapshot)
                    .collect(),
            });
            for id in ids {
                tree.remove(tree.plan_close(id, ClosePolicy::default()).unwrap());
            }
        }

        let snapshot_ids = |ids: &[u64]| {
            stack
                .snapshots_for_ids(ids)
                .into_iter()
                .map(|tab| tab.position.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(snapshot_ids(&[20, 40, 30, 20]), [30, 40, 20]);
        assert_eq!(snapshot_ids(&[20, 999]), [20]);
        assert!(snapshot_ids(&[]).is_empty());
    }

    #[test]
    fn restoring_across_entries_preserves_remaining_undo_order() {
        let mut tree = TabTree::new();
        for id in [10, 20, 30, 40, 50, 60] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let mut stack = ClosedTabs::default();
        for (closed_at, ids) in [(1000, [10, 20]), (2000, [30, 40]), (3000, [50, 60])] {
            let doomed = HashSet::from(ids);
            stack.push(CloseEntry {
                closed_at,
                tabs: tree
                    .closed_positions_in_tree_order(&doomed)
                    .map(snapshot)
                    .collect(),
            });
            for id in ids {
                tree.remove(tree.plan_close(id, ClosePolicy::default()).unwrap());
            }
        }

        stack.restore(&HashMap::from([(20, 200), (30, 300), (40, 400), (50, 500)]));

        let remaining: Vec<_> = stack
            .list()
            .map(|entry| {
                let ids: Vec<_> = entry.tabs.iter().map(|tab| tab.position.id).collect();
                (entry.closed_at, ids)
            })
            .collect();
        assert_eq!(remaining, [(3000, vec![60]), (1000, vec![10])]);
    }

    fn snapshot(position: ClosedPosition) -> ClosedTab {
        let id = position.id;
        ClosedTab {
            position,
            title: format!("Tab {id}").into(),
            custom_title: None,
            url: format!("https://notes.test/{id}"),
            container: Some(format!("session-{id}")),
            favicon: None,
            history: Some(format!("history-{id}")),
            session_storage: None,
        }
    }

    #[test]
    fn a_closed_tab_leaves_only_a_container_that_is_gone() {
        #[cfg(not(feature = "containers"))]
        let containers = Containers::default();
        #[cfg(feature = "containers")]
        let containers = Containers::parse(
            "[[container]]\nid = 'work'\nname = 'Work'\ncolor = 'blue'\nicon = 'briefcase'",
        )
        .unwrap();
        let mut tree = TabTree::default();
        tree.insert(1, 0, Placement::PanelEnd);
        let position = tree.closed_position(1, &HashSet::from([1]));
        let reopened = |container: &str| {
            let mut tab = snapshot(position);
            tab.container = Some(container.into());
            tab.leave_missing_container(&containers);
            (tab.container, tab.history)
        };
        #[cfg(feature = "containers")]
        assert_eq!(
            reopened("work"),
            (Some("work".into()), Some("history-1".into()))
        );
        assert_eq!(reopened("gone"), (None, None));
    }

    #[test]
    fn undo_close_restores_one_entry_across_two_panels() {
        let mut tree = TabTree::new();
        for (panel, ids) in [(0, [10, 20, 30]), (1, [40, 50, 60])] {
            for id in ids {
                tree.insert(id, panel, Placement::PanelEnd);
            }
        }
        tree.insert(21, 0, Placement::LastChildOf(20));
        tree.fold(20);
        let policy = ClosePolicy::default();
        let (roots, doomed) = tree.close_targets(&[50, 20], policy);
        let mut stack = ClosedTabs::default();
        stack.push(CloseEntry {
            closed_at: 1000,
            tabs: tree
                .closed_positions_in_tree_order(&doomed)
                .map(snapshot)
                .collect(),
        });
        for root in roots {
            tree.remove(tree.plan_close(root, policy).unwrap());
        }
        assert_eq!(tree.panel_tab_ids(0, false), [10, 30]);
        assert_eq!(tree.panel_tab_ids(1, false), [40, 60]);

        let entry = stack.list().next().unwrap();
        let snapshots = entry.selection(20, RestoreScope::Entry);
        let saved_ids: Vec<_> = snapshots.iter().map(|tab| tab.position.id).collect();
        assert_eq!(saved_ids, [20, 21, 50]);
        let replacements = HashMap::from([(20, 200), (21, 210), (50, 500)]);
        for tab in snapshots {
            let mut position = tab.position;
            let id = replacements[&position.id];
            position.remap_anchors(&replacements);
            tree.insert(id, position.panel, Placement::PanelEnd);
            tree.restore_position(id, position, None);
        }
        for tab in snapshots {
            tree.set_folded(replacements[&tab.position.id], tab.position.folded);
        }
        stack.restore(&replacements);

        assert_eq!(tree.panel_tab_ids(0, false), [10, 200, 210, 30]);
        assert_eq!(tree.panel_tab_ids(1, false), [40, 500, 60]);
        assert_eq!(tree.parent_tab(210), Some(200));
        assert!(tree.is_folded(200));
        assert!(stack.is_empty());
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
        let tabs = tree
            .closed_positions_in_tree_order(&doomed)
            .map(snapshot)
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
