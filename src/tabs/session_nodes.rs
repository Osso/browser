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
