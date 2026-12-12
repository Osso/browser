use std::collections::{HashMap, HashSet};

use super::{Drop, PanelId, TabId, TabTree};
use crate::tabs::Node;

impl TabTree {
    /// Include explicitly selected rows and descendants of selected folded branches.
    pub fn command_move_ids(&self, selected: &[TabId]) -> Vec<TabId> {
        self.selected_move_ids(selected, !self.flat)
    }

    #[cfg(any(test, feature = "panels"))]
    pub fn move_numbered_command_tabs(
        &mut self,
        ids: &[TabId],
        panel: PanelId,
        local_pins: bool,
    ) -> Vec<TabId> {
        let Some(source) = ids.first().and_then(|&id| self.panel(id)) else {
            return Vec::new();
        };
        if source == panel {
            return Vec::new();
        }
        if !local_pins {
            return self.move_command_tabs_to_edge(ids, panel, false);
        }
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut regular = selected.clone();
        for node in self.nodes.iter().take_while(|node| node.pinned) {
            regular.remove(&node.id);
        }
        let mut moved = self.move_selected_command_items(
            &regular,
            Drop {
                panel,
                parent: None,
                before: None,
            },
        );
        let selected_pins = self
            .nodes
            .iter_mut()
            .take_while(|node| node.pinned)
            .filter(|node| selected.contains(&node.id));
        for pin in selected_pins {
            pin.panel = panel;
            moved.push(pin.id);
        }
        moved
    }

    pub fn move_command_tabs_to_edge(
        &mut self,
        ids: &[TabId],
        panel: PanelId,
        start: bool,
    ) -> Vec<TabId> {
        let items: HashSet<_> = ids.iter().copied().collect();
        let before = start
            .then(|| self.first_command_root_after_cut(panel, &items))
            .flatten();
        self.move_selected_command_items(
            &items,
            Drop {
                panel,
                parent: None,
                before,
            },
        )
    }

    fn first_command_root_after_cut(
        &self,
        panel: PanelId,
        items: &HashSet<TabId>,
    ) -> Option<TabId> {
        self.nodes
            .iter()
            // All ancestors of the first surviving row precede it in this panel.
            .find(|node| !node.pinned && node.panel == panel && !items.contains(&node.id))
            .map(|node| node.id)
    }

    /// Relocate exactly these rows into the tab list. Preserve links within the moved block.
    pub fn move_command_items(&mut self, ids: &[TabId], drop: Drop) -> Vec<TabId> {
        let items: HashSet<_> = ids.iter().copied().collect();
        self.move_selected_command_items(&items, drop)
    }

    fn move_selected_command_items(&mut self, items: &HashSet<TabId>, drop: Drop) -> Vec<TabId> {
        if items.is_empty() {
            return Vec::new();
        }
        let orphans = self.command_orphan_parents(items);
        if !self.valid_command_drop(drop, items, &orphans) {
            return Vec::new();
        }
        let moving = self.cut_command_items(drop, items, &orphans);
        let moved = moving.iter().map(|node| node.id).collect();
        let mut moving = crate::tabs::menu::preorder_nodes(&moving, &HashMap::new());
        for node in &mut moving {
            node.parent = node.parent.or(drop.parent);
        }
        let index = self.insertion_index(drop);
        self.nodes.splice(index..index, moving);
        self.enforce_depth_limit();
        self.unfold_leaves();
        moved
    }

    fn command_orphan_parents(&self, items: &HashSet<TabId>) -> HashMap<TabId, Option<TabId>> {
        const SMALL_SELECTION: usize = 32;
        if items.len() <= SMALL_SELECTION {
            return items
                .iter()
                .map(|&id| {
                    let parent = self
                        .ancestors(id)
                        .find(|ancestor| !items.contains(ancestor));
                    (id, parent)
                })
                .collect();
        }
        let mut orphans = HashMap::with_capacity(items.len());
        // In preorder, any selected parent has already resolved its surviving ancestor.
        for node in self.nodes.iter().filter(|node| items.contains(&node.id)) {
            let parent = remaining_parent(node.parent, &orphans);
            orphans.insert(node.id, parent);
        }
        orphans
    }

    fn valid_command_drop(
        &self,
        drop: Drop,
        items: &HashSet<TabId>,
        orphans: &HashMap<TabId, Option<TabId>>,
    ) -> bool {
        let valid_parent = drop.parent.is_none_or(|id| {
            !items.contains(&id) && self.eligible_opener(id, drop.panel).is_some()
        });
        valid_parent
            && drop.before.is_none_or(|id| {
                !items.contains(&id)
                    && self.eligible_opener(id, drop.panel).is_some_and(|index| {
                        remaining_parent(self.nodes[index].parent, orphans) == drop.parent
                    })
            })
    }

    fn cut_command_items(
        &mut self,
        drop: Drop,
        items: &HashSet<TabId>,
        orphans: &HashMap<TabId, Option<TabId>>,
    ) -> Vec<Node> {
        let mut moving: Vec<_> = self
            .nodes
            .extract_if(.., |node| {
                if items.contains(&node.id) {
                    return true;
                }
                node.parent = remaining_parent(node.parent, orphans);
                false
            })
            .collect();
        for node in &mut moving {
            node.panel = drop.panel;
            node.pinned = false;
            node.parent = node.parent.filter(|id| items.contains(id));
        }
        moving
    }
}

fn remaining_parent(
    parent: Option<TabId>,
    orphans: &HashMap<TabId, Option<TabId>>,
) -> Option<TabId> {
    parent.and_then(|id| orphans.get(&id).copied().unwrap_or(Some(id)))
}

#[cfg(test)]
mod tests {
    use super::{Drop, TabTree};
    use crate::tabs::Placement;

    #[test]
    fn command_move_scope_includes_selected_folded_branches_once_in_display_order() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 1, Placement::PanelEnd);
        tree.insert(6, 1, Placement::LastChildOf(5));
        tree.insert(7, 0, Placement::PanelEnd);
        tree.set_pinned(7, true);
        tree.fold(2);
        for flat in [false, true] {
            tree.set_flat(flat);
            assert_eq!(
                tree.command_move_ids(&[6, 7, 999, 3, 1, 2, 2]),
                [7, 1, 2, 3, 6]
            );
            tree.set_folded(1, true);
            let expected = if flat {
                vec![1, 2, 3]
            } else {
                vec![1, 2, 3, 4]
            };
            assert_eq!(tree.command_move_ids(&[1, 2, 3]), expected);
            let expected = if flat { vec![2] } else { vec![2, 3] };
            assert_eq!(tree.command_move_ids(&[2]), expected);
            tree.set_folded(1, false);
        }
    }

    #[test]
    fn numbered_move_leaves_open_descendants_and_carries_folded_descendants() {
        let mut tree = TabTree::new();
        tree.insert(10, 1, Placement::PanelEnd);
        tree.insert(11, 1, Placement::LastChildOf(10));
        tree.insert(12, 1, Placement::LastChildOf(11));
        tree.insert(13, 1, Placement::LastChildOf(10));
        tree.insert(20, 2, Placement::PanelEnd);
        tree.fold(11);
        let ids = tree.command_move_ids(&[10, 11]);
        assert!(tree.move_numbered_command_tabs(&ids, 1, false).is_empty());
        assert_eq!(
            tree.move_numbered_command_tabs(&ids, 2, false),
            [10, 11, 12]
        );
        assert_eq!(tree.branch(10), [10, 11, 12]);
        assert!(tree.is_folded(11));
        assert_eq!(tree.parent(13), None);
        assert_eq!(tree.panel_tab_ids(1, false), [13]);
        assert_eq!(tree.panel_tab_ids(2, false), [20, 10, 11, 12]);
    }

    #[test]
    fn numbered_move_orders_regular_tabs_before_local_pins_and_ignores_duplicate_ids() {
        let mut tree = TabTree::new();
        for id in 1..=4 {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.set_pinned(3, true);
        tree.set_pinned(1, true);
        tree.insert(5, 1, Placement::PanelEnd);
        assert!(
            tree.move_numbered_command_tabs(&[999, 1], 1, true)
                .is_empty()
        );
        assert_eq!(
            tree.move_numbered_command_tabs(&[4, 1, 3, 2, 3, 999], 1, true),
            [2, 4, 3, 1]
        );
        assert_eq!(tree.panel_tab_ids(1, false), [5, 2, 4]);
        assert_eq!(tree.pins_in_scope(Some(1)), [3, 1]);
        assert!(tree.move_numbered_command_tabs(&[5, 1], 1, true).is_empty());
    }

    #[test]
    fn numbered_move_transfers_local_pins_but_unpins_global_pins() {
        let mut tree = TabTree::new();
        tree.insert(10, 1, Placement::PanelEnd);
        tree.set_pinned(10, true);
        assert_eq!(tree.move_numbered_command_tabs(&[10], 2, true), [10]);
        assert_eq!(tree.pins_in_scope(Some(2)), [10]);
        assert_eq!(tree.move_numbered_command_tabs(&[10], 1, false), [10]);
        assert_eq!(tree.panel_tab_ids(1, false), [10]);
        assert!(!tree.is_pinned(10));
    }

    #[test]
    fn moving_many_ancestor_pairs_promotes_remaining_descendants_to_nearest_survivor() {
        let mut tree = TabTree::new();
        let mut ids = Vec::new();
        let mut expected = Vec::new();
        for root in (1..=160).step_by(4) {
            tree.insert(root, 0, Placement::PanelEnd);
            tree.insert(root + 1, 0, Placement::LastChildOf(root));
            tree.insert(root + 2, 0, Placement::LastChildOf(root + 1));
            tree.insert(root + 3, 0, Placement::LastChildOf(root + 2));
            ids.extend([root + 2, root + 1]);
            expected.extend([root + 1, root + 2]);
        }
        ids.push(999);
        assert_eq!(tree.move_command_tabs_to_edge(&ids, 1, false), expected);
        for root in (1..=160).step_by(4) {
            assert_eq!(tree.parent(root + 3), Some(root));
            assert_eq!(tree.parent(root + 1), None);
            assert_eq!(tree.parent(root + 2), Some(root + 1));
        }
    }

    #[test]
    fn cutting_command_items_promotes_staying_children_and_preserves_moved_siblings() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::PanelEnd);
        tree.insert(6, 1, Placement::PanelEnd);
        assert_eq!(
            tree.move_command_tabs_to_edge(&[4, 1, 2], 1, false),
            [1, 2, 4]
        );
        assert_eq!(tree.panel_tab_ids(0, false), [3, 5]);
        assert_eq!(tree.parent(3), None);
        assert_eq!(tree.panel_tab_ids(1, false), [6, 1, 2, 4]);
        assert_eq!(tree.parent(2), Some(1));
        assert_eq!(tree.parent(4), Some(1));
    }

    #[test]
    fn edge_moves_deduplicate_selected_ids_and_keep_storage_order() {
        let mut tree = TabTree::new();
        tree.insert(10, 1, Placement::PanelEnd);
        tree.insert(11, 1, Placement::LastChildOf(10));
        tree.insert(20, 1, Placement::PanelEnd);
        tree.insert(30, 2, Placement::PanelEnd);
        assert_eq!(
            tree.move_command_tabs_to_edge(&[20, 10, 999, 10], 2, false),
            [10, 20]
        );
        assert_eq!(tree.panel_tab_ids(1, false), [11]);
        assert_eq!(tree.panel_tab_ids(2, false), [30, 10, 20]);
        assert_eq!(
            tree.move_command_tabs_to_edge(&[20, 10, 10], 2, true),
            [10, 20]
        );
        assert_eq!(tree.panel_tab_ids(2, false), [10, 20, 30]);
        let before = tree.clone();
        assert!(tree.move_command_tabs_to_edge(&[], 2, true).is_empty());
        assert_eq!(tree, before);
    }

    #[test]
    fn moving_to_start_uses_the_first_surviving_deep_descendant() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        for id in 2..=40 {
            tree.insert(id, 0, Placement::LastChildOf(id - 1));
        }
        tree.insert(41, 0, Placement::PanelEnd);
        tree.insert(42, 1, Placement::PanelStart);
        tree.set_pinned(42, true);
        let moved = (1..=39).rev().collect::<Vec<_>>();
        assert_eq!(
            tree.move_command_tabs_to_edge(&moved, 0, true),
            (1..=39).collect::<Vec<_>>()
        );
        assert_eq!(tree.panel_tab_ids(0, false), (1..=41).collect::<Vec<_>>());
        assert_eq!(tree.parent(40), None);
        assert_eq!(tree.parent(39), Some(38));
        assert_eq!(tree.pinned(), [42]);
    }

    #[test]
    fn moving_a_selection_to_the_start_uses_the_promoted_child_as_the_anchor() {
        let mut tree = TabTree::new();
        tree.insert(10, 1, Placement::PanelEnd);
        tree.insert(11, 1, Placement::LastChildOf(10));
        tree.insert(20, 1, Placement::PanelEnd);
        // A pin in the same panel is not a tab-list anchor.
        tree.insert(30, 1, Placement::PanelStart);
        tree.set_pinned(30, true);
        let ids = tree.command_move_ids(&[10, 20]);
        assert_eq!(tree.move_command_tabs_to_edge(&ids, 1, true), [10, 20]);
        assert_eq!(tree.panel_tab_ids(1, false), [10, 20, 11]);
        assert_eq!(tree.pinned(), [30]);
        assert_eq!(tree.parent(11), None);
        assert_eq!(tree.move_command_tabs_to_edge(&ids, 1, false), [10, 20]);
        assert_eq!(tree.panel_tab_ids(1, false), [11, 10, 20]);
    }

    #[test]
    fn moving_sparse_selection_keeps_direct_child_links_contiguous() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 1, Placement::PanelEnd);
        tree.insert(6, 1, Placement::LastChildOf(5));
        let moved = tree.move_command_items(
            &[1, 3, 4],
            Drop {
                panel: 1,
                parent: Some(5),
                before: Some(6),
            },
        );
        assert_eq!(moved, [1, 3, 4]);
        assert_eq!(tree.panel_tab_ids(1, false), [5, 1, 4, 3, 6]);
        assert_eq!(tree.branch(1), [1, 4]);
        assert_eq!(tree.parent_tab(3), Some(5));
        assert_eq!(tree.panel_tab_ids(0, false), [2]);
        assert_eq!(tree.parent_tab(2), None);
    }

    #[test]
    fn command_drop_before_a_promoted_child_uses_its_surviving_parent() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(2));
        tree.insert(5, 0, Placement::LastChildOf(1));
        tree.insert(6, 0, Placement::PanelEnd);

        assert_eq!(
            tree.move_command_items(
                &[4, 2],
                Drop {
                    panel: 0,
                    parent: Some(1),
                    before: Some(3),
                },
            ),
            [2, 4]
        );
        assert_eq!(tree.panel_tab_ids(0, false), [1, 2, 4, 3, 5, 6]);
        assert_eq!(tree.parent_tab(2), Some(1));
        assert_eq!(tree.parent_tab(3), Some(1));
        assert_eq!(tree.branch(2), [2, 4]);
        assert_eq!(tree.parent_tab(5), Some(1));
        assert_eq!(tree.parent_tab(6), None);
    }

    #[test]
    fn sparse_move_under_an_unselected_descendant_keeps_all_links_acyclic() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(1));
        tree.insert(5, 0, Placement::LastChildOf(2));
        tree.insert(6, 0, Placement::PanelEnd);
        assert_eq!(
            tree.move_command_items(
                &[1, 3, 4],
                Drop {
                    panel: 0,
                    parent: Some(2),
                    before: Some(5)
                }
            ),
            [1, 3, 4]
        );
        assert_eq!(tree.panel_tab_ids(0, false), [2, 1, 4, 3, 5, 6]);
        assert_eq!(tree.parent_tab(2), None);
        assert_eq!(tree.parent_tab(1), Some(2));
        assert_eq!(tree.parent_tab(4), Some(1));
        assert_eq!(tree.parent_tab(3), Some(2));
        assert_eq!(tree.branch(2), [2, 1, 4, 3, 5]);
        assert_eq!(tree.branch(1), [1, 4]);
        assert_eq!(tree.branch(6), [6]);
    }

    #[test]
    fn sparse_edge_move_carries_folded_descendants_and_unpins_selected_global_pins() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::LastChildOf(3));
        tree.insert(5, 0, Placement::LastChildOf(1));
        tree.insert(6, 0, Placement::PanelEnd);
        tree.insert(7, 1, Placement::PanelEnd);
        tree.set_pinned(6, true);
        tree.fold(3);
        let ids = tree.command_move_ids(&[5, 6, 3, 1]);
        assert_eq!(ids, [6, 1, 3, 4, 5]);

        assert_eq!(tree.move_command_tabs_to_edge(&ids, 1, false), ids);
        assert!(tree.pinned().is_empty());
        assert_eq!(tree.panel_tab_ids(1, false), [7, 6, 1, 5, 3, 4]);
        assert_eq!(tree.branch(1), [1, 5]);
        assert_eq!(tree.branch(3), [3, 4]);
        assert!(tree.is_folded(3));
        assert_eq!(tree.panel_tab_ids(0, false), [2]);
        assert_eq!(tree.parent_tab(2), None);
    }

    #[test]
    fn rejected_command_drops_preserve_the_tree_and_fold_state() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::LastChildOf(2));
        tree.insert(4, 0, Placement::PanelEnd);
        tree.insert(5, 1, Placement::PanelEnd);
        tree.set_folded(2, true);
        let before = tree.clone();
        for drop in [
            Drop {
                panel: 0,
                parent: Some(2),
                before: None,
            },
            Drop {
                panel: 0,
                parent: Some(1),
                before: Some(2),
            },
            Drop {
                panel: 0,
                parent: Some(1),
                before: Some(4),
            },
            Drop {
                panel: 0,
                parent: Some(5),
                before: None,
            },
        ] {
            assert!(tree.move_command_items(&[2], drop).is_empty());
            assert_eq!(tree, before);
        }
        assert_eq!(
            tree.move_command_items(
                &[2],
                Drop {
                    panel: 1,
                    parent: Some(5),
                    before: None
                }
            ),
            [2]
        );
        assert_eq!(tree.panel_tab_ids(0, false), [1, 3, 4]);
        assert_eq!(tree.parent(3), Some(1));
        assert_eq!(tree.panel_tab_ids(1, false), [5, 2]);
        assert_eq!(tree.parent(2), Some(5));
        assert!(!tree.is_folded(2));
    }

    #[test]
    fn moving_an_open_parent_below_the_active_child_does_not_move_its_siblings() {
        let mut tree = TabTree::new();
        tree.insert(10, 1, Placement::PanelEnd);
        tree.insert(11, 1, Placement::LastChildOf(10));
        tree.insert(12, 1, Placement::LastChildOf(10));
        let ids = tree.command_move_ids(&[10]);
        assert_eq!(
            tree.move_command_items(
                &ids,
                Drop {
                    panel: 1,
                    parent: Some(11),
                    before: None
                }
            ),
            [10]
        );
        assert_eq!(tree.panel_tab_ids(1, false), [11, 10, 12]);
        assert_eq!(tree.parent(10), Some(11));
        assert_eq!(tree.parent(12), None);
    }
}
