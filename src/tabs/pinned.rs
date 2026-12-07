use super::{PanelId, TabId, TabTree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinSlot {
    Before(TabId),
    After(TabId),
    End,
}

impl TabTree {
    pub fn pins_in_scope(&self, panel: Option<PanelId>) -> Vec<TabId> {
        self.nodes
            .iter()
            .take_while(|node| node.pinned)
            .filter(|node| panel.is_none_or(|panel| node.panel == panel))
            .map(|node| node.id)
            .collect()
    }

    /// Pins the tabs without taking their descendants and inserts them at a grid slot.
    pub fn pin_at(&mut self, ids: &[TabId], slot: PinSlot) {
        let adjacent = match slot {
            PinSlot::Before(id) | PinSlot::After(id) => Some(id),
            PinSlot::End => None,
        };
        if adjacent.is_some_and(|id| ids.contains(&id) || !self.is_pinned(id)) {
            return;
        }
        let mut pins = Vec::with_capacity(ids.len());
        for &id in ids {
            self.set_pinned(id, true);
            if let Some(index) = self.index(id) {
                pins.push(self.nodes.remove(index));
            }
        }
        let index = match slot {
            PinSlot::Before(id) => self.index(id).expect("pin anchor exists"),
            PinSlot::After(id) => self.index(id).expect("pin anchor exists") + 1,
            PinSlot::End => self.nodes.iter().take_while(|node| node.pinned).count(),
        };
        self.nodes.splice(index..index, pins);
    }
}

#[cfg(test)]
mod tests {
    use super::{PinSlot, TabTree};
    use crate::tabs::Placement;

    #[test]
    fn pinning_a_folded_parent_does_not_hide_its_later_children() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.fold(1);

        tree.set_pinned(1, true);
        assert!(!tree.is_folded(1));
        tree.set_pinned(1, false);
        tree.insert(3, 0, Placement::LastChildOf(1));

        assert_eq!(tree.parent_tab(3), Some(1));
        assert!(!tree.is_folded(1));
        assert!(!tree.is_hidden(3));
    }

    #[test]
    fn panel_pins_keep_global_order_but_omit_other_panels() {
        let mut tree = TabTree::new();
        for (id, panel) in [(4, 0), (5, 1), (6, 0)] {
            tree.insert(id, panel, Placement::PanelEnd);
            tree.set_pinned(id, true);
        }
        assert_eq!(tree.pins_in_scope(Some(0)), [4, 6]);
        assert_eq!(tree.pins_in_scope(Some(1)), [5]);
        assert_eq!(tree.pins_in_scope(None), [4, 5, 6]);
        tree.insert(7, 0, Placement::PanelStart);
        tree.insert(8, 1, Placement::PanelEnd);
        tree.set_pinned(5, false);
        assert_eq!(tree.pins_in_scope(Some(0)), [4, 6]);
        assert!(tree.pins_in_scope(Some(1)).is_empty());
        tree.set_pinned(8, true);
        assert_eq!(tree.pins_in_scope(None), [4, 6, 8]);
        assert_eq!(tree.pins_in_scope(Some(1)), [8]);
    }

    #[test]
    fn positional_pin_drop_clears_only_the_empty_parent_fold() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        tree.insert(4, 0, Placement::LastChildOf(3));
        tree.insert(5, 1, Placement::PanelEnd);
        tree.set_pinned(5, true);
        tree.fold(1);
        tree.fold(3);

        tree.pin_at(&[2], PinSlot::Before(5));

        assert_eq!(tree.pinned(), [2, 5]);
        assert_eq!(tree.panel_tab_ids(0, false), [1, 3, 4]);
        assert_eq!(tree.parent_tab(2), None);
        assert_eq!(tree.parent_tab(4), Some(3));
        assert!(!tree.is_folded(1));
        assert!(tree.is_folded(3));
        assert!(tree.is_hidden(4));
    }

    #[test]
    fn positional_pin_drop_moves_tiles_and_keeps_unpinned_children() {
        let mut tree = TabTree::new();
        for id in 1..=4 {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.insert(5, 0, Placement::LastChildOf(4));
        tree.pin_at(&[1, 2, 3], PinSlot::End);
        tree.pin_at(&[4], PinSlot::Before(2));
        assert_eq!(tree.pinned(), [1, 4, 2, 3]);
        tree.pin_at(&[1, 4], PinSlot::After(2));
        assert_eq!(tree.pinned(), [2, 1, 4, 3]);
        tree.pin_at(&[4], PinSlot::After(4));
        assert_eq!(tree.pinned(), [2, 1, 4, 3]);
        assert_eq!(tree.panel_tab_ids(0, false), [5]);
        assert_eq!(tree.parent_tab(5), None);
        // An unpinned anchor is not a grid slot.
        tree.insert(6, 0, Placement::PanelEnd);
        tree.pin_at(&[6], PinSlot::Before(5));
        assert_eq!(tree.pinned(), [2, 1, 4, 3]);
        assert_eq!(tree.panel_tab_ids(0, false), [5, 6]);
    }

    #[test]
    fn pinning_at_the_end_follows_the_existing_pins() {
        let mut tree = TabTree::new();
        for id in 1..=3 {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.pin_at(&[2], PinSlot::End);
        tree.pin_at(&[3, 1], PinSlot::End);
        assert_eq!(tree.pinned(), [2, 3, 1]);
    }
}
