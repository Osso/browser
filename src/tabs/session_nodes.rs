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
        let (pinned, tree): (Vec<_>, Vec<_>) = nodes.into_iter().partition(|node| node.pinned);
        let pins = pinned.into_iter().map(Node::from_pinned_session);
        let mut ancestors: Vec<(PanelId, TabId)> = Vec::new();
        let tree = tree.into_iter().map(|saved| {
            let parent = saved.parent.map(|parent| (saved.panel, parent));
            while ancestors.last().is_some_and(|last| Some(*last) != parent) {
                ancestors.pop();
            }
            let parent = ancestors.last().map(|&(_, id)| id);
            ancestors.push((saved.panel, saved.id));
            Node {
                id: saved.id,
                panel: saved.panel,
                parent,
                pinned: false,
                folded: saved.folded,
            }
        });
        Self {
            nodes: pins.chain(tree).collect(),
        }
    }
}

impl Node {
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
        tree.toggle_fold(42);
        let layout: Vec<_> = tree.rows(0).iter().map(|row| (row.id, row.level)).collect();
        assert_eq!(layout, [(42, 0), (43, 1), (44, 2), (50, 0)]);
    }
}
