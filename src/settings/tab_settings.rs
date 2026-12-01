use crate::engine::TabId;
use crate::prefs::Prefs;
use crate::tabs::{PanelId, Placement, TabTree};

pub struct TabSettings<'a>(pub &'a Prefs);

impl TabSettings<'_> {
    pub fn new_tab(
        &self,
        tree: &TabTree,
        panel: PanelId,
        active: TabId,
        button: bool,
    ) -> Placement {
        let (rule, pinned) = if button {
            (
                "tabs.move_new_tab_button",
                "tabs.move_new_tab_button_active_pin",
            )
        } else {
            ("tabs.move_new_tab", "tabs.move_new_tab_active_pin")
        };
        let rule = self.0.str(rule);
        match rule {
            "start" => Placement::PanelStart,
            "end" | "none" => Placement::PanelEnd,
            _ if tree.panel(active) != Some(panel) => Placement::PanelEnd,
            _ if tree.is_pinned(active) => panel_edge(self.0.str(pinned)),
            _ => relative_tab(rule, active),
        }
    }

    pub fn page_opened(
        &self,
        tree: &TabTree,
        active_panel: PanelId,
        active: TabId,
        opener: TabId,
    ) -> (PanelId, Placement) {
        let panel = self.opener_panel(tree, opener, active_panel);
        let placement = self
            .opener_placement(tree, panel, opener)
            .unwrap_or_else(|| self.new_tab(tree, panel, active, false));
        (panel, placement)
    }

    fn opener_panel(&self, tree: &TabTree, opener: TabId, active_panel: PanelId) -> PanelId {
        if tree.is_pinned(opener) || self.0.bool("tabs.move_new_tab_parent_active_panel") {
            return active_panel;
        }
        tree.panel(opener).unwrap_or(active_panel)
    }

    fn opener_placement(&self, tree: &TabTree, panel: PanelId, opener: TabId) -> Option<Placement> {
        if tree.is_pinned(opener) {
            return Some(panel_edge(self.0.str("tabs.move_new_tab_pin")));
        }
        if tree.panel(opener) != Some(panel) {
            return None;
        }
        let placement = match self.0.str("tabs.move_new_tab_parent") {
            "none" => return None,
            "default" if self.0.bool("tabs.move_new_tab_parent_indent") => {
                Placement::LastChildOf(opener)
            }
            "default" => Placement::AfterOpenerBranch(opener),
            "start" => Placement::PanelStart,
            "end" => Placement::PanelEnd,
            rule => relative_tab(rule, opener),
        };
        Some(placement)
    }
}

fn panel_edge(rule: &str) -> Placement {
    match rule {
        "start" => Placement::PanelStart,
        "end" => Placement::PanelEnd,
        _ => unreachable!("invalid panel edge: {rule}"),
    }
}

fn relative_tab(rule: &str, tab: TabId) -> Placement {
    match rule {
        "before" => Placement::BeforeOpener(tab),
        "after" | "sibling" => Placement::AfterOpenerBranch(tab),
        "first_child" => Placement::FirstChildOf(tab),
        "last_child" => Placement::LastChildOf(tab),
        _ => unreachable!("invalid relative placement: {rule}"),
    }
}
