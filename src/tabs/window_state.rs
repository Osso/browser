use std::collections::{BTreeMap, HashMap, HashSet};

use crate::engine::TabId;

use super::TabTree;

impl TabTree {
    pub fn ids(&self) -> impl Iterator<Item = TabId> + '_ {
        self.nodes.iter().map(|node| node.id)
    }

    /// Sidebery includes hidden descendants when a folded tab is selected.
    pub fn window_move_ids(&self, ids: &[TabId]) -> Vec<TabId> {
        self.selected_move_ids(ids, true)
    }

    /// Detach these exact tabs, preserving internal links in the moved set.
    pub fn detach_tabs(&mut self, ids: &[TabId]) -> Self {
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut moved = Self::new();
        let mut promotions = HashMap::new();
        self.nodes.retain_mut(|node| {
            let surviving_parent = node
                .parent
                .and_then(|parent| promotions.get(&parent).copied().unwrap_or(Some(parent)));
            if selected.contains(&node.id) {
                promotions.insert(node.id, surviving_parent);
                let mut incoming = node.clone();
                incoming.last_used = 0;
                incoming.parent = node.parent.filter(|parent| selected.contains(parent));
                moved.nodes.push(incoming);
                return false;
            }
            node.parent = surviving_parent;
            true
        });
        self.recent_tabs.retain(|id| !selected.contains(id));
        self.unfold_leaves();
        // A selected grandchild can become a root between a moved parent and its child.
        moved.nodes = super::menu::preorder_nodes(&moved.nodes, &HashMap::new());
        moved.unfold_leaves();
        moved
    }

    pub fn append_tabs(&mut self, incoming: Self) {
        let pins = self.nodes.iter().take_while(|node| node.pinned).count();
        let mut pinned = Vec::new();
        let mut panels = BTreeMap::<_, Vec<_>>::new();
        for node in incoming.nodes {
            if node.pinned {
                pinned.push(node);
            } else {
                panels.entry(node.panel).or_default().push(node);
            }
        }
        self.nodes.splice(pins..pins, pinned);
        for (panel, nodes) in panels {
            let end = self.panel_end(panel);
            self.nodes.splice(end..end, nodes);
        }
        self.enforce_depth_limit();
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::TabId;
    use crate::tabs::{Expansion, Placement, TabTree};
    use std::collections::HashMap;

    fn assert_forest(tree: &TabTree, edges: &[(TabId, Option<TabId>)]) {
        let parents: HashMap<_, _> = edges.iter().copied().collect();
        assert_eq!(tree.ids().count(), edges.len());
        for &(id, parent) in edges {
            assert_eq!(tree.parent_tab(id), parent);
            let expected: Vec<_> = edges
                .iter()
                .filter_map(|&(candidate, _)| {
                    let ancestors = std::iter::successors(Some(candidate), |tab| parents[tab]);
                    ancestors
                        .into_iter()
                        .any(|ancestor| ancestor == id)
                        .then_some(candidate)
                })
                .collect();
            assert_eq!(tree.branch(id), expected, "branch {id}");
        }
        let roots = |id| parents[&id].is_none();
        assert_eq!(
            tree.ids().filter(|&id| roots(id)).collect::<Vec<_>>(),
            edges
                .iter()
                .filter_map(|&(id, parent)| parent.is_none().then_some(id))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn detaching_every_subset_preserves_parent_links_and_complete_branches() {
        let edges = [
            (1, None),
            (2, Some(1)),
            (3, Some(2)),
            (4, Some(1)),
            (5, Some(4)),
        ];
        let mut original = TabTree::new();
        for (id, parent) in edges {
            original.insert(
                id,
                0,
                parent.map_or(Placement::PanelEnd, Placement::LastChildOf),
            );
        }
        let parents: HashMap<_, _> = edges.into_iter().collect();
        for mask in 0..(1 << edges.len()) {
            let selected = |id: TabId| mask & (1 << (id - 1)) != 0;
            let ids: Vec<_> = edges
                .iter()
                .filter_map(|&(id, _)| selected(id).then_some(id))
                .collect();
            let mut source = original.clone();
            let moved = source.detach_tabs(&ids);
            let incoming: Vec<_> = edges
                .iter()
                .filter(|&&(id, _)| selected(id))
                .map(|&(id, parent)| (id, parent.filter(|&p| selected(p))))
                .collect();
            let remaining: Vec<_> = edges
                .iter()
                .filter(|&&(id, _)| !selected(id))
                .map(|&(id, parent)| {
                    let parent = std::iter::successors(parent, |ancestor| parents[ancestor])
                        .find(|&ancestor| !selected(ancestor));
                    (id, parent)
                })
                .collect();
            assert_forest(&moved, &incoming);
            assert_forest(&source, &remaining);
        }
    }

    #[test]
    fn flat_window_moves_still_carry_folded_descendants_but_commands_do_not() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 1, Placement::PanelEnd);
        tree.insert(6, 1, Placement::LastChildOf(5));
        tree.fold(2);
        tree.fold(5);
        let selected = [4, 2, 2, 99];
        assert_eq!(tree.window_move_ids(&selected), [2, 3, 4]);
        assert_eq!(tree.command_move_ids(&selected), [2, 3, 4]);
        tree.set_flat(true);
        assert_eq!(tree.window_move_ids(&selected), [2, 3, 4]);
        assert_eq!(tree.command_move_ids(&selected), [2, 4]);
    }

    #[test]
    fn moved_branches_start_without_activity_in_the_target_window() {
        let manual = Expansion {
            auto_fold: false,
            keep_recent: 0,
        };
        let mut source = TabTree::new();
        source.insert(10, 0, Placement::PanelEnd);
        source.insert(11, 0, Placement::LastChildOf(10));
        for _ in 0..3 {
            source.expand(10, manual);
        }
        let mut target = TabTree::new();
        for (parent, child) in [(1, 2), (3, 4)] {
            target.insert(parent, 0, Placement::PanelEnd);
            target.insert(child, 0, Placement::LastChildOf(parent));
        }
        target.expand(1, manual);
        target.append_tabs(source.detach_tabs(&[10, 11]));
        target.expand(
            3,
            Expansion {
                auto_fold: true,
                keep_recent: 1,
            },
        );
        // Source activity counts are not comparable with this window's counts.
        assert!(!target.is_folded(1));
        assert!(target.is_folded(10));
        assert!(!target.is_folded(3));
    }

    #[test]
    fn moving_the_last_tab_empties_the_source_and_appends_the_tab() {
        let mut source = TabTree::new();
        source.insert(1, 2, Placement::PanelEnd);
        let mut target = TabTree::new();
        target.insert(2, 2, Placement::PanelEnd);
        target.append_tabs(source.detach_tabs(&[1]));
        assert_eq!(source.ids().count(), 0);
        assert_eq!(target.panel_tab_ids(2, false), [2, 1]);
        assert_eq!(target.parent_tab(1), None);
        target.append_tabs(source.detach_tabs(&[99]));
        assert_eq!(target.panel_tab_ids(2, false), [2, 1]);
    }

    #[test]
    fn window_move_keeps_activation_history_local_even_when_a_tab_returns() {
        let mut source = TabTree::new();
        let mut target = TabTree::new();
        for id in [1, 2, 3] {
            source.insert(id, 0, Placement::PanelEnd);
            source.activate(id, id, Expansion::default(), false);
        }
        for id in [4, 5] {
            target.insert(id, 0, Placement::PanelEnd);
            target.activate(id, id, Expansion::default(), false);
        }

        target.append_tabs(source.detach_tabs(&[2]));
        assert_eq!(source.recent_in_panel(0).collect::<Vec<_>>(), [3, 1]);
        assert_eq!(target.recent_in_panel(0).collect::<Vec<_>>(), [5, 4]);
        target.activate(2, 5, Expansion::default(), false);
        assert_eq!(target.recent_in_panel(0).collect::<Vec<_>>(), [2, 5, 4]);

        source.append_tabs(target.detach_tabs(&[2]));
        assert_eq!(source.recent_in_panel(0).collect::<Vec<_>>(), [3, 1]);
        source.activate(2, 3, Expansion::default(), false);
        assert_eq!(source.recent_in_panel(0).collect::<Vec<_>>(), [2, 3, 1]);
    }

    #[test]
    fn window_move_appends_pins_in_source_order_before_regular_tabs() {
        let mut source = TabTree::new();
        let mut target = TabTree::new();
        for (id, panel) in [(1, 1), (2, 0), (3, 1)] {
            source.insert(id, panel, Placement::PanelEnd);
            source.set_pinned(id, true);
        }
        for (id, panel) in [(4, 0), (5, 1)] {
            target.insert(id, panel, Placement::PanelEnd);
            target.set_pinned(id, true);
        }
        source.insert(6, 0, Placement::PanelEnd);
        source.insert(7, 1, Placement::PanelEnd);
        target.insert(8, 0, Placement::PanelEnd);
        target.insert(9, 1, Placement::PanelEnd);
        target.append_tabs(source.detach_tabs(&[7, 3, 2, 6, 1]));
        assert_eq!(target.pinned(), [4, 5, 1, 2, 3]);
        assert_eq!(target.pins_in_scope(Some(0)), [4, 2]);
        assert_eq!(target.pins_in_scope(Some(1)), [5, 1, 3]);
        assert_eq!(target.panel_tab_ids(0, false), [8, 6]);
        assert_eq!(target.panel_tab_ids(1, false), [9, 7]);
        assert_eq!(source.ids().count(), 0);
    }

    #[test]
    fn window_move_appends_each_incoming_branch_to_its_own_panel() {
        let mut source = TabTree::new();
        for (root, panel) in [(10, 1), (20, 0), (30, 1)] {
            source.insert(root, panel, Placement::PanelEnd);
            source.insert(root + 1, panel, Placement::LastChildOf(root));
        }
        source.fold(20);
        let mut target = TabTree::new();
        for (root, panel) in [(40, 1), (50, 0), (60, 2)] {
            target.insert(root, panel, Placement::PanelEnd);
            target.insert(root + 1, panel, Placement::LastChildOf(root));
        }
        target.append_tabs(source.detach_tabs(&[31, 20, 11, 10, 21]));

        assert_eq!(target.panel_tab_ids(0, false), [50, 51, 20, 21]);
        assert_eq!(target.panel_tab_ids(1, false), [40, 41, 10, 11, 31]);
        assert_eq!(target.panel_tab_ids(2, false), [60, 61]);
        assert_eq!(target.branch(20), [20, 21]);
        assert_eq!(target.branch(10), [10, 11]);
        assert_eq!(target.parent_tab(31), None);
        assert!(target.is_folded(20));
        assert_eq!(source.panel_tab_ids(1, false), [30]);
        assert!(source.panel_tab_ids(0, false).is_empty());
    }

    #[test]
    fn sparse_window_move_keeps_direct_selected_children_in_their_parents_branch() {
        let mut source = TabTree::new();
        source.insert(1, 0, Placement::PanelEnd);
        source.insert(2, 0, Placement::LastChildOf(1));
        source.insert(3, 0, Placement::LastChildOf(2));
        source.insert(4, 0, Placement::LastChildOf(1));
        let mut target = TabTree::new();
        target.append_tabs(source.detach_tabs(&[1, 3, 4]));
        assert_eq!(target.panel_tab_ids(0, false), [1, 4, 3]);
        assert_eq!(target.parent_tab(4), Some(1));
        assert_eq!(target.branch(1), [1, 4]);
        assert_eq!(target.parent_tab(3), None);
        assert_eq!(source.panel_tab_ids(0, false), [2]);
        assert_eq!(source.parent_tab(2), None);
    }

    #[test]
    fn sparse_window_move_carries_the_selected_folded_branch_without_its_unselected_parent() {
        let mut source = TabTree::new();
        source.insert(1, 0, Placement::PanelEnd);
        source.insert(2, 0, Placement::LastChildOf(1));
        source.insert(3, 0, Placement::LastChildOf(2));
        source.insert(4, 0, Placement::LastChildOf(3));
        source.insert(5, 0, Placement::LastChildOf(1));
        source.fold(3);
        let ids = source.window_move_ids(&[5, 3, 1]);
        assert_eq!(ids, [1, 3, 4, 5]);

        let mut target = TabTree::new();
        target.insert(6, 0, Placement::PanelEnd);
        target.append_tabs(source.detach_tabs(&ids));
        assert_eq!(target.panel_tab_ids(0, false), [6, 1, 5, 3, 4]);
        assert_eq!(target.branch(1), [1, 5]);
        assert_eq!(target.branch(3), [3, 4]);
        assert!(target.is_folded(3));
        assert_eq!(
            target.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
            [6, 1, 5, 3]
        );
        assert_eq!(source.panel_tab_ids(0, false), [2]);
        assert_eq!(source.parent_tab(2), None);
    }

    #[test]
    fn window_move_respects_destination_tree_depth() {
        let mut source = TabTree::new();
        source.insert(10, 1, Placement::PanelEnd);
        source.insert(11, 1, Placement::LastChildOf(10));
        source.insert(12, 1, Placement::LastChildOf(11));
        source.fold(11);
        let mut target = TabTree::new();
        target.set_depth_limit(Some(1));

        target.append_tabs(source.detach_tabs(&[10, 11, 12]));

        assert_eq!(target.branch(10), [10, 11, 12]);
        assert_eq!(target.parent(12), Some(10));
        assert!(!target.is_folded(11));
    }

    #[test]
    fn window_move_preserves_folded_subtree_and_outdents_survivors() {
        let mut source = TabTree::new();
        source.insert(10, 1, Placement::PanelEnd);
        source.insert(11, 1, Placement::LastChildOf(10));
        source.insert(12, 1, Placement::LastChildOf(11));
        source.insert(13, 1, Placement::LastChildOf(10));
        source.insert(20, 0, Placement::PanelEnd);
        source.set_pinned(20, true);
        source.fold(11);

        let ids = source.window_move_ids(&[20, 11, 11, 99]);
        assert_eq!(ids, [20, 11, 12]);
        let mut target = TabTree::new();
        target.insert(30, 1, Placement::PanelEnd);
        target.append_tabs(source.detach_tabs(&ids));
        assert_eq!(target.pinned(), [20]);
        assert_eq!(target.branch(11), [11, 12]);
        let rows = target.rows(1);
        assert_eq!((rows[0].id, rows[1].id, rows[1].level), (30, 11, 0));
        assert!(rows[1].folded);
        assert_eq!(source.branch(10), [10, 13]);

        let ids = source.window_move_ids(&[10]);
        target.append_tabs(source.detach_tabs(&ids));
        assert_eq!(source.rows(1)[0].level, 0);
        assert_eq!(target.branch(10), [10]);
    }
}
