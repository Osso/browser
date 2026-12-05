use super::{Node, PanelId, TabId, TabTree};

pub(crate) struct SessionNode {
    pub id: TabId,
    pub panel: PanelId,
    pub parent: Option<TabId>,
    pub pinned: bool,
    pub folded: bool,
}

impl TabTree {
    pub(crate) fn session_nodes(&self) -> impl Iterator<Item = SessionNode> + '_ {
        self.nodes.iter().map(|node| SessionNode {
            id: node.id,
            panel: node.panel,
            parent: node.parent,
            pinned: node.pinned,
            folded: node.folded,
        })
    }

    pub(crate) fn from_session(nodes: impl IntoIterator<Item = SessionNode>) -> Self {
        let mut saved_nodes = nodes.into_iter().peekable();
        let mut restored = Vec::with_capacity(saved_nodes.size_hint().0);
        while let Some(pin) = saved_nodes.next_if(|node| node.pinned) {
            restored.push(Node::from_pinned_session(pin));
        }
        let pin_end = restored.len();
        let mut later_pins = Vec::new();
        let mut ancestors = Vec::new();
        for saved in saved_nodes {
            if saved.pinned {
                later_pins.push(Node::from_pinned_session(saved));
            } else {
                restored.push(Node::from_unpinned_session(saved, &mut ancestors));
            }
        }
        if !later_pins.is_empty() {
            restored.splice(pin_end..pin_end, later_pins);
        }
        Self {
            nodes: restored,
            ..Self::new()
        }
    }
}

impl Node {
    fn from_unpinned_session(saved: SessionNode, ancestors: &mut Vec<(PanelId, TabId)>) -> Self {
        let parent = saved.parent.map(|parent| (saved.panel, parent));
        while ancestors.last().is_some_and(|last| Some(*last) != parent) {
            ancestors.pop();
        }
        let parent = ancestors.last().map(|&(_, id)| id);
        ancestors.push((saved.panel, saved.id));
        Self {
            folded: saved.folded,
            ..Self::new(saved.id, saved.panel, parent)
        }
    }

    fn from_pinned_session(node: SessionNode) -> Self {
        Self {
            pinned: true,
            ..Self::new(node.id, node.panel, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: TabId, parent: Option<TabId>) -> SessionNode {
        SessionNode {
            id,
            panel: 0,
            parent,
            pinned: false,
            folded: false,
        }
    }

    #[test]
    fn branch_and_selected_roots_match_parent_links_across_tree_shapes() {
        for parents in [
            [None, None, None, None, None, None],
            [None, Some(1), Some(1), Some(1), Some(1), Some(1)],
            [None, Some(1), Some(2), Some(3), Some(4), Some(5)],
            [None, Some(1), Some(2), Some(1), None, Some(5)],
        ] {
            let tree = TabTree::from_session(parents.iter().enumerate().map(|(index, &parent)| {
                SessionNode {
                    folded: index % 2 == 0,
                    ..node(index as TabId + 1, parent)
                }
            }));
            let ancestors = |mut id: TabId| {
                let mut ancestors = Vec::new();
                while let Some(parent) = parents[id as usize - 1] {
                    ancestors.push(parent);
                    id = parent;
                }
                ancestors
            };
            let count = parents.len() as TabId;
            for root in 1..=count {
                let expected: Vec<_> = (1..=count)
                    .filter(|&id| id == root || ancestors(id).contains(&root))
                    .collect();
                assert_eq!(tree.branch(root), expected);
            }
            for mask in 0..(1 << count) {
                let selected: Vec<_> = (1..=count)
                    .rev()
                    .filter(|id| mask & (1 << (id - 1)) != 0)
                    .collect();
                let expected: Vec<_> = selected
                    .iter()
                    .copied()
                    .filter(|&id| {
                        !ancestors(id)
                            .iter()
                            .any(|ancestor| selected.contains(ancestor))
                    })
                    .collect();
                assert_eq!(tree.branch_roots(&selected), expected);
            }
        }
    }

    #[test]
    fn sorting_nested_session_branches_preserves_their_preorder() {
        let depth: TabId = 2048;
        let chain = (1..=depth).map(|id| node(id, (id > 1).then(|| id - 1)));
        let mut tree = TabTree::from_session(chain.chain([node(depth + 1, None)]));
        tree.sort_subtrees(&[1, depth + 1], |a, b| b.cmp(&a));
        let expected: Vec<_> = std::iter::once(depth + 1).chain(1..=depth).collect();
        assert_eq!(tree.ordered_ids().collect::<Vec<_>>(), expected);
        assert_eq!(tree.parent_tab(depth), Some(depth - 1));
    }

    #[test]
    fn session_restore_places_interleaved_pins_first_and_repairs_parents() {
        let pin = |id, parent| SessionNode {
            pinned: true,
            folded: true,
            ..node(id, parent)
        };
        let tree = TabTree::from_session([
            pin(1, None),
            node(2, Some(7)),
            pin(3, Some(2)),
            node(4, Some(2)),
            SessionNode {
                panel: 1,
                ..node(5, Some(4))
            },
            pin(6, None),
            node(7, Some(3)),
            node(8, Some(4)),
        ]);
        assert_eq!(
            tree.ordered_ids().collect::<Vec<_>>(),
            [1, 3, 6, 2, 4, 5, 7, 8]
        );
        assert_eq!(tree.branch(2), [2, 4]);
        assert_eq!(tree.parent_tab(5), None);
        assert_eq!(tree.parent_tab(7), None);
        assert_eq!(tree.parent_tab(8), None);
        for pin in [1, 3, 6] {
            assert!(tree.is_pinned(pin));
            assert!(!tree.is_folded(pin));
            assert_eq!(tree.parent_tab(pin), None);
        }
    }

    #[test]
    fn session_round_trip_preserves_pins_panels_and_hidden_descendants() {
        let tree = TabTree::from_session([
            SessionNode {
                panel: 3,
                pinned: true,
                ..node(7, None)
            },
            SessionNode {
                folded: true,
                ..node(42, None)
            },
            SessionNode {
                folded: true,
                ..node(19, Some(42))
            },
            node(12, Some(19)),
            node(50, None),
            SessionNode {
                panel: 3,
                ..node(99, None)
            },
        ]);
        let saved: Vec<_> = tree
            .session_nodes()
            .map(|node| (node.id, node.panel, node.parent, node.pinned, node.folded))
            .collect();
        assert_eq!(
            saved,
            [
                (7, 3, None, true, false),
                (42, 0, None, false, true),
                (19, 0, Some(42), false, true),
                (12, 0, Some(19), false, false),
                (50, 0, None, false, false),
                (99, 3, None, false, false),
            ]
        );
    }

    #[test]
    fn restored_preorder_keeps_pins_and_nested_folds() {
        let nodes = [
            SessionNode {
                pinned: true,
                ..node(7, None)
            },
            SessionNode {
                folded: true,
                ..node(42, None)
            },
            node(43, Some(42)),
            node(44, Some(43)),
            node(50, None),
            SessionNode {
                panel: 3,
                ..node(99, None)
            },
        ];
        let mut tree = TabTree::from_session(nodes);
        assert_eq!(tree.pinned(), [7]);
        let rows = tree.rows(0);
        assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [42, 50]);
        assert_eq!(rows[0].branch_len, 2);
        assert_eq!(tree.rows(3)[0].id, 99);
        tree.set_folded(42, false);
        let layout: Vec<_> = tree.rows(0).iter().map(|row| (row.id, row.level)).collect();
        assert_eq!(layout, [(42, 0), (43, 1), (44, 2), (50, 0)]);
    }
}
