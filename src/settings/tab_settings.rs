use crate::engine::TabId;
use crate::prefs::Prefs;
use crate::tabs::{
    CloseChildren, ClosePolicy, CloseWarning, Expansion, PanelId, Placement, Successor, TabTree,
};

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
            _ if tree.is_pinned(active) && self.0.str("tabs.pinned_position") != "panel" => {
                panel_edge(self.0.str(pinned))
            }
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
        let opener = if tree.is_folded(opener) && self.0.bool("tabs.ignore_folded_parent") {
            tree.parent(opener)
        } else {
            Some(opener)
        };
        let placement = opener
            .and_then(|opener| self.opener_placement(tree, panel, opener))
            .unwrap_or_else(|| self.new_tab(tree, panel, active, false));
        (panel, placement)
    }

    pub fn depth_limit(&self) -> Option<usize> {
        self.0.str("tabs.tree_limit").parse().ok()
    }

    pub fn expansion(&self) -> Expansion {
        Expansion {
            auto_fold: self.0.bool("tabs.auto_fold"),
            keep_recent: self.0.str("tabs.auto_fold_except").parse().unwrap_or(0),
        }
    }

    pub fn close_policy(&self) -> ClosePolicy {
        let children = match self.0.str("tabs.remove_children") {
            "all" => CloseChildren::All,
            "folded" => CloseChildren::Folded,
            "none" => CloseChildren::None,
            _ => unreachable!("invalid child close policy"),
        };
        let successor = match self.0.str("tabs.activate_after_closing") {
            "next" => Successor::Next,
            "prev" => Successor::Previous,
            "prev_act" => Successor::RecentlyActive,
            "none" => Successor::Native,
            _ => unreachable!("invalid close successor"),
        };
        ClosePolicy {
            children,
            promote_first_child: self.0.str("tabs.remove_outdent") == "first_child",
            successor,
            stay_in_panel: self.0.bool("tabs.activate_after_closing_stay_in_panel"),
            global_history: self.0.bool("tabs.activate_after_closing_global"),
            include_hidden: !self.0.bool("tabs.activate_after_closing_no_folded"),
        }
    }

    pub fn close_warning(&self) -> CloseWarning {
        match self.0.str("tabs.warn_on_multi_close") {
            "any" => CloseWarning::Any,
            "collapsed" => CloseWarning::Hidden,
            "none" => CloseWarning::None,
            _ => unreachable!("invalid multi-close warning"),
        }
    }

    fn opener_panel(&self, tree: &TabTree, opener: TabId, active_panel: PanelId) -> PanelId {
        let restrict = self.0.bool("tabs.move_new_tab_parent_active_panel");
        let use_general = self.0.str("tabs.move_new_tab_parent") == "none";
        if tree.is_pinned(opener) || restrict || use_general {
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

#[cfg(test)]
mod tests {
    use super::TabSettings;
    use crate::prefs::{PrefValue, Prefs};
    use crate::tabs::{Placement, TabTree};

    #[test]
    fn relative_new_tabs_use_the_global_pin_fallback_across_panels() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(20, 1, Placement::PanelEnd);
        tree.set_pinned(10, true);
        for key in ["tabs.move_new_tab", "tabs.move_new_tab_button"] {
            prefs.set(key, PrefValue::Str("after".into())).unwrap();
        }
        for button in [true, false] {
            assert_eq!(
                TabSettings(&prefs).new_tab(&tree, 1, 10, button),
                Placement::PanelStart
            );
        }
        prefs
            .set("tabs.pinned_position", PrefValue::Str("panel".into()))
            .unwrap();
        for button in [true, false] {
            assert_eq!(
                TabSettings(&prefs).new_tab(&tree, 1, 10, button),
                Placement::PanelEnd
            );
        }
    }

    #[test]
    fn defaults_and_overrides_use_the_right_opening_source_and_panel() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 1, Placement::PanelEnd);
        let settings = TabSettings(&prefs);
        assert_eq!(
            settings.page_opened(&tree, 1, 2, 1),
            (0, Placement::LastChildOf(1))
        );
        assert_eq!(settings.new_tab(&tree, 1, 2, true), Placement::PanelEnd);
        prefs
            .set(
                "tabs.move_new_tab_button",
                PrefValue::Str("first_child".into()),
            )
            .unwrap();
        prefs
            .set(
                "tabs.move_new_tab_parent_active_panel",
                PrefValue::Bool(true),
            )
            .unwrap();
        let settings = TabSettings(&prefs);
        assert_eq!(
            settings.page_opened(&tree, 1, 2, 1),
            (1, Placement::PanelEnd)
        );
        assert_eq!(
            settings.new_tab(&tree, 1, 2, true),
            Placement::FirstChildOf(2)
        );
        assert_eq!(settings.new_tab(&tree, 1, 2, false), Placement::PanelEnd);
        tree.set_pinned(2, true);
        assert_eq!(settings.new_tab(&tree, 1, 2, true), Placement::PanelStart);
        assert_eq!(
            settings.page_opened(&tree, 0, 1, 2),
            (0, Placement::PanelStart)
        );
    }
}
