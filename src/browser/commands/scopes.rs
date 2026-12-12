use gpui_kit::{Context, Window};

use super::{Browser, Destination, PanelId, TabId, TabTree};

impl Browser {
    pub(super) fn run_close_or_unload(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scope) = PanelCloseScope::from_command(command) else {
            return self.run_unload_command(command, window, cx);
        };
        let targets =
            panel_close_targets(&self.tree, self.sidebar_destination(), self.active, scope);
        if !targets.is_empty() {
            self.close_tabs_without_children(&targets, window, cx);
        }
    }

    fn run_unload_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.active_panel;
        let targets = match command {
            "unload_all_tabs_in_panel" => self.tree.panel_tab_ids(panel, true),
            "unload_other_tabs_in_panel" => self.other_tabs_to_unload(),
            "unload_folded_tabs_in_panel" => self
                .tree
                .ordered_unpinned(Some(panel), false)
                .into_iter()
                .filter(|&id| self.tree.is_hidden_by_fold(id))
                .collect(),
            "unload_all_tabs_in_inact_panels" => self.inactive_tabs_to_unload(window, cx),
            _ => return,
        };
        self.unload_tabs_in_bulk(&targets, window, cx);
        cx.notify();
    }

    fn other_tabs_to_unload(&self) -> Vec<TabId> {
        let mut keep = self.selected_tabs();
        if keep.is_empty() {
            keep.push(self.active);
        }
        let include_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
        other_panel_tabs(&self.tree, &keep, include_pins)
    }

    fn inactive_tabs_to_unload(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<TabId> {
        let Some(active_panel) = self.tree.panel(self.active) else {
            return Vec::new();
        };
        let keep_panel = match self.sidebar_destination() {
            Destination::Tabs(panel) => panel,
            _ => active_panel,
        };
        if keep_panel != active_panel {
            self.activate_before_unloading(keep_panel, window, cx);
        }
        let local_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
        self.panel_ids()
            .into_iter()
            .filter(|&panel| panel != keep_panel)
            .flat_map(|panel| self.tree.panel_tab_ids(panel, local_pins))
            .collect()
    }

    fn activate_before_unloading(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.tree.panel_tab_ids(panel, false);
        let last = self
            .panel_tabs
            .get(&panel)
            .copied()
            .filter(|tab| rows.contains(tab));
        let candidate = last.or_else(|| rows.first().copied());
        let loaded_only = self
            .prefs
            .borrow()
            .bool("tabs.activate_last_on_panel_switch_loaded_only");
        let target = match candidate {
            Some(tab) if loaded_only && self.is_unloaded(tab) => {
                rows.into_iter().find(|&tab| !self.is_unloaded(tab))
            }
            tab => tab,
        };
        if let Some(tab) = target {
            self.select_tab(tab, window, cx);
        }
    }
}

fn other_panel_tabs(tree: &TabTree, keep: &[TabId], include_pins: bool) -> Vec<TabId> {
    let Some(panel) = keep.first().and_then(|&tab| tree.panel(tab)) else {
        return Vec::new();
    };
    tree.panel_tab_ids(panel, include_pins)
        .into_iter()
        .filter(|id| !keep.contains(id))
        .collect()
}

#[derive(Clone, Copy)]
enum PanelCloseScope {
    Above,
    Below,
    Others,
}

impl PanelCloseScope {
    fn from_command(command: &str) -> Option<Self> {
        match command {
            "rm_tabs_above_in_panel" => Some(Self::Above),
            "rm_tabs_below_in_panel" => Some(Self::Below),
            "rm_tabs_other_in_panel" => Some(Self::Others),
            _ => None,
        }
    }
}

fn panel_close_targets(
    tree: &TabTree,
    shown: Destination,
    active: TabId,
    scope: PanelCloseScope,
) -> Vec<TabId> {
    let Destination::Tabs(panel) = shown else {
        return Vec::new();
    };
    let ids = tree.panel_tab_ids(panel, false);
    let Some(index) = ids.iter().position(|&tab| tab == active) else {
        return Vec::new();
    };
    match scope {
        PanelCloseScope::Above => ids[..index].to_vec(),
        PanelCloseScope::Below => ids[index + 1..].to_vec(),
        PanelCloseScope::Others => ids.into_iter().filter(|&id| id != active).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Destination, PanelCloseScope, TabTree, other_panel_tabs, panel_close_targets};
    use crate::tabs::Placement;

    #[test]
    fn unloading_others_uses_the_first_targets_panel_and_preserves_every_selected_tab() {
        let mut tree = TabTree::default();
        for (id, panel) in [(11, 1), (21, 2), (22, 2), (23, 2), (24, 2)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        tree.set_pinned(24, true);
        assert_eq!(other_panel_tabs(&tree, &[21, 23], true), [24, 22]);
        assert_eq!(other_panel_tabs(&tree, &[21, 23], false), [22]);
    }

    #[test]
    fn panel_close_scopes_require_a_shown_tab_panel_with_the_active_regular_tab() {
        let mut tree = TabTree::default();
        for (id, panel) in [(10, 0), (20, 0), (30, 0), (40, 1), (50, 0)] {
            tree.insert(id, panel, Placement::PanelEnd);
        }
        tree.set_pinned(50, true);
        for (command, expected) in [
            ("rm_tabs_above_in_panel", vec![10]),
            ("rm_tabs_below_in_panel", vec![30]),
            ("rm_tabs_other_in_panel", vec![10, 30]),
        ] {
            let scope = PanelCloseScope::from_command(command).unwrap();
            assert_eq!(
                panel_close_targets(&tree, Destination::Tabs(0), 20, scope),
                expected
            );
            #[cfg(feature = "bookmarks")]
            {
                assert!(panel_close_targets(&tree, Destination::Bookmarks, 20, scope).is_empty());
            }
            assert!(panel_close_targets(&tree, Destination::History, 20, scope).is_empty());
            assert!(panel_close_targets(&tree, Destination::Tabs(1), 20, scope).is_empty());
            assert!(panel_close_targets(&tree, Destination::Tabs(0), 50, scope).is_empty());
        }
        // Unload commands share the dispatcher but never close tabs.
        assert!(PanelCloseScope::from_command("unload_other_tabs_in_panel").is_none());
    }
}
