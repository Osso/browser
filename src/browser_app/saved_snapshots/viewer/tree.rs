use std::collections::{HashMap, HashSet};

use crate::session::{TabId, TabSession, WindowSession};
use crate::snapshots::TabKey;

#[derive(Default)]
pub(super) struct TreeFolds {
    pub(super) windows: HashSet<usize>,
    pub(super) panels: HashSet<(usize, String)>,
    branches: HashSet<TabKey>,
}

impl TreeFolds {
    pub(super) fn toggle_branch(&mut self, key: TabKey) {
        toggle(&mut self.branches, key);
    }

    pub(super) fn branch_folded(&self, key: TabKey, tab: &TabSession) -> bool {
        tab.folded ^ self.branches.contains(&key)
    }

    pub(super) fn visible_tabs(&self, window: usize, saved: &WindowSession) -> HashSet<TabId> {
        let mut visible = HashSet::new();
        let mut expanded = HashSet::new();
        for tab in &saved.tabs {
            if tab.parent.is_some_and(|parent| !expanded.contains(&parent)) {
                continue;
            }
            visible.insert(tab.id);
            if !self.branch_folded(TabKey(window, tab.id), tab) {
                expanded.insert(tab.id);
            }
        }
        visible
    }

    pub(super) fn selection_branch(&self, key: TabKey, saved: &WindowSession) -> Vec<TabId> {
        let Some(tab) = saved.tabs.iter().find(|tab| tab.id == key.1) else {
            return Vec::new();
        };
        if !self.branch_folded(key, tab) {
            return vec![tab.id];
        }
        let mut branch = HashSet::from([tab.id]);
        for tab in &saved.tabs {
            if tab.parent.is_some_and(|parent| branch.contains(&parent)) {
                branch.insert(tab.id);
            }
        }
        branch.into_iter().collect()
    }
}

pub(super) fn toggle<T: Eq + std::hash::Hash>(values: &mut HashSet<T>, key: T) {
    if !values.remove(&key) {
        values.insert(key);
    }
}

pub(super) type FoldsBySnapshot = HashMap<std::path::PathBuf, TreeFolds>;

#[cfg(test)]
mod tests {
    use super::TreeFolds;
    use crate::session::{TabSession, WindowSession};
    use crate::snapshots::TabKey;
    use std::collections::HashSet;

    #[test]
    fn unfolding_a_branch_does_not_unfold_its_nested_branch_or_other_windows() {
        let window = WindowSession {
            active_panel: "tabs".into(),
            active_tab: Some(7),
            panels: vec![],
            tabs: [
                (7, None, true),
                (9, Some(7), true),
                (13, Some(9), false),
                (26, None, false),
            ]
            .into_iter()
            .map(|(id, parent, folded)| TabSession {
                id,
                parent,
                folded,
                ..TabSession::default()
            })
            .collect(),
        };
        let mut folds = TreeFolds::default();
        assert_eq!(folds.visible_tabs(0, &window), HashSet::from([7, 26]));
        let branch: HashSet<_> = folds
            .selection_branch(TabKey(0, 7), &window)
            .into_iter()
            .collect();
        assert_eq!(branch, HashSet::from([7, 9, 13]));
        folds.toggle_branch(TabKey(0, 7));
        assert_eq!(folds.visible_tabs(0, &window), HashSet::from([7, 9, 26]));
        assert_eq!(folds.visible_tabs(1, &window), HashSet::from([7, 26]));
        assert_eq!(folds.selection_branch(TabKey(0, 7), &window), vec![7]);
    }
}
