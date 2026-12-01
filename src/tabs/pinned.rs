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
            .filter(|node| node.pinned && panel.is_none_or(|panel| node.panel == panel))
            .map(|node| node.id)
            .collect()
    }

    /// Changes the owner panel without changing the pin's native position.
    pub fn move_panel_pin(&mut self, id: TabId, panel: PanelId) {
        if let Some(index) = self.index(id).filter(|&index| self.nodes[index].pinned) {
            self.nodes[index].panel = panel;
        }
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
    fn panel_pins_keep_global_order_but_omit_other_panels() {
        let mut tree = TabTree::new();
        for (id, panel) in [(4, 0), (5, 1), (6, 0)] {
            tree.insert(id, panel, Placement::PanelEnd);
            tree.set_pinned(id, true);
        }
        assert_eq!(tree.pins_in_scope(Some(0)), [4, 6]);
        assert_eq!(tree.pins_in_scope(Some(1)), [5]);
        assert_eq!(tree.pins_in_scope(None), [4, 5, 6]);
    }

    #[test]
    fn moving_a_panel_pin_keeps_it_pinned_and_keeps_native_order() {
        let mut tree = TabTree::new();
        for (id, panel) in [(4, 0), (5, 1), (6, 0)] {
            tree.insert(id, panel, Placement::PanelEnd);
            tree.set_pinned(id, true);
        }
        tree.move_panel_pin(4, 1);
        assert_eq!(tree.pins_in_scope(Some(0)), [6]);
        assert_eq!(tree.pins_in_scope(Some(1)), [4, 5]);
        assert_eq!(tree.pinned(), [4, 5, 6]);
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
    }
}
