use super::{Browser, PanelId, Placement, TabId, TabTree};

impl Browser {
    pub(in crate::browser) fn sidebar_link_placement(&self, after: bool) -> Placement {
        if after {
            return link_after_tab(&self.tree, self.active_panel, self.active);
        }
        self.new_tab_placement()
    }
}

fn link_after_tab(tree: &TabTree, panel: PanelId, active: TabId) -> Placement {
    if tree.panel(active) != Some(panel) || tree.is_pinned(active) {
        return Placement::PanelEnd;
    }
    if tree.parent_tab(active).is_some() && tree.is_parent(active) {
        return Placement::FirstChildOf(active);
    }
    Placement::AfterOpenerBranch(active)
}

#[cfg(test)]
mod tests {
    use super::{Placement, TabTree, link_after_tab};

    #[test]
    fn after_opening_keeps_a_nested_branch_contiguous_at_the_next_row() {
        let mut tree = TabTree::default();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::FirstChildOf(1));
        tree.insert(3, 0, Placement::FirstChildOf(2));
        let placement = link_after_tab(&tree, 0, 2);
        tree.insert(4, 0, placement);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 2, 4, 3]);
        assert_eq!(tree.parent_tab(4), Some(2));
        assert_eq!(tree.parent_tab(3), Some(2));
        assert_eq!(link_after_tab(&tree, 1, 3), Placement::PanelEnd);

        let placement = link_after_tab(&tree, 0, 1);
        tree.insert(5, 0, placement);
        assert_eq!(tree.ordered_unpinned(Some(0), false), [1, 2, 4, 3, 5]);
        assert_eq!(tree.parent_tab(5), None);
    }

    #[test]
    fn opening_after_an_ineligible_active_tab_appends_to_the_destination_panel() {
        let mut tree = TabTree::default();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::PanelEnd);
        tree.insert(8, 1, Placement::PanelEnd);
        tree.set_pinned(1, true);
        let pinned_opener = link_after_tab(&tree, 0, 1);
        tree.insert(3, 0, pinned_opener);
        assert_eq!(tree.panel_tab_ids(0, false), [2, 3]);
        let other_panel = link_after_tab(&tree, 1, 2);
        tree.insert(9, 1, other_panel);
        assert_eq!(tree.panel_tab_ids(1, false), [8, 9]);
    }
}
