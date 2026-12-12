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
            "default" => self.unmanaged_page_placement(tree, panel, opener),
            "start" => Placement::PanelStart,
            "end" => Placement::PanelEnd,
            rule => relative_tab(rule, opener),
        };
        Some(placement)
    }

    fn unmanaged_page_placement(&self, tree: &TabTree, panel: PanelId, opener: TabId) -> Placement {
        // WebKit supplies the opener but no insertion index. An unmanaged open starts at the panel tail.
        let Some(previous) = tree.panel_tab_ids(panel, false).last().copied() else {
            return Placement::PanelEnd;
        };
        let after_opener = previous == opener || tree.ancestors(previous).any(|id| id == opener);
        let indent = self.0.bool("tabs.tree") && self.0.bool("tabs.move_new_tab_parent_indent");
        if after_opener && indent {
            return Placement::LastChildOf(opener);
        }
        if after_opener {
            return Placement::AfterOpenerBranch(opener);
        }
        if tree.parent(previous) == tree.parent(opener) {
            return Placement::AfterOpenerBranch(previous);
        }
        Placement::PanelEnd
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
    use crate::tabs::{CloseChildren, Placement, Successor, TabTree};

    fn set_choice(prefs: &mut Prefs, key: &str, value: &str) {
        prefs.set(key, PrefValue::Str(value.into())).unwrap();
    }

    #[test]
    fn depth_and_expansion_preferences_map_to_limits() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let settings = TabSettings(&prefs);
        assert_eq!(settings.depth_limit(), None);
        assert!(!settings.expansion().auto_fold);
        assert_eq!(settings.expansion().keep_recent, 0);

        set_choice(&mut prefs, "tabs.tree_limit", "3");
        set_choice(&mut prefs, "tabs.auto_fold_except", "2");
        prefs.set("tabs.auto_fold", PrefValue::Bool(true)).unwrap();
        let settings = TabSettings(&prefs);
        assert_eq!(settings.depth_limit(), Some(3));
        assert!(settings.expansion().auto_fold);
        assert_eq!(settings.expansion().keep_recent, 2);
    }

    #[test]
    fn child_close_policy_maps_removal_and_promotion_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let default = TabSettings(&prefs).close_policy();
        assert!(matches!(default.children, CloseChildren::Folded));
        assert!(!default.promote_first_child);

        set_choice(&mut prefs, "tabs.remove_children", "all");
        assert!(matches!(
            TabSettings(&prefs).close_policy().children,
            CloseChildren::All
        ));
        set_choice(&mut prefs, "tabs.remove_children", "none");
        set_choice(&mut prefs, "tabs.remove_outdent", "first_child");
        let policy = TabSettings(&prefs).close_policy();
        assert!(matches!(policy.children, CloseChildren::None));
        assert!(policy.promote_first_child);
    }

    #[test]
    fn successor_preference_selects_next_previous_history_or_native() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        assert!(matches!(
            TabSettings(&prefs).close_policy().successor,
            Successor::Next
        ));
        set_choice(&mut prefs, "tabs.activate_after_closing", "prev");
        assert!(matches!(
            TabSettings(&prefs).close_policy().successor,
            Successor::Previous
        ));
        set_choice(&mut prefs, "tabs.activate_after_closing", "prev_act");
        assert!(matches!(
            TabSettings(&prefs).close_policy().successor,
            Successor::RecentlyActive
        ));
        set_choice(&mut prefs, "tabs.activate_after_closing", "none");
        assert!(matches!(
            TabSettings(&prefs).close_policy().successor,
            Successor::Native
        ));
    }

    #[test]
    fn successor_flags_independently_control_panel_history_and_hidden_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let default = TabSettings(&prefs).close_policy();
        assert!(!default.stay_in_panel);
        assert!(!default.global_history);
        assert!(!default.include_hidden);

        prefs
            .set(
                "tabs.activate_after_closing_stay_in_panel",
                PrefValue::Bool(true),
            )
            .unwrap();
        let policy = TabSettings(&prefs).close_policy();
        assert!(policy.stay_in_panel);
        assert!(!policy.global_history);
        assert!(!policy.include_hidden);
        prefs
            .set("tabs.activate_after_closing_global", PrefValue::Bool(true))
            .unwrap();
        let policy = TabSettings(&prefs).close_policy();
        assert!(policy.stay_in_panel);
        assert!(policy.global_history);
        assert!(!policy.include_hidden);
        prefs
            .set(
                "tabs.activate_after_closing_no_folded",
                PrefValue::Bool(false),
            )
            .unwrap();
        let policy = TabSettings(&prefs).close_policy();
        assert!(policy.stay_in_panel);
        assert!(policy.global_history);
        assert!(policy.include_hidden);
    }

    #[test]
    fn multi_close_warning_matches_visible_and_hidden_branches() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        set_choice(&mut prefs, "tabs.remove_children", "all");
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::LastChildOf(10));
        let expanded = tree
            .plan_close(10, TabSettings(&prefs).close_policy())
            .unwrap();
        tree.fold(10);
        let folded = tree
            .plan_close(10, TabSettings(&prefs).close_policy())
            .unwrap();

        for (value, visible, hidden) in [
            ("any", true, true),
            ("collapsed", false, true),
            ("none", false, false),
        ] {
            set_choice(&mut prefs, "tabs.warn_on_multi_close", value);
            let warning = TabSettings(&prefs).close_warning();
            assert_eq!(expanded.requires_confirmation(warning), visible, "{value}");
            assert_eq!(folded.requires_confirmation(warning), hidden, "{value}");
        }
    }

    #[test]
    fn panel_pins_use_the_active_pin_edge_for_relative_new_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        set_choice(&mut prefs, "tabs.pinned_position", "panel");
        set_choice(&mut prefs, "tabs.move_new_tab", "after");
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.set_pinned(10, true);
        for (edge, expected) in [
            ("start", Placement::PanelStart),
            ("end", Placement::PanelEnd),
        ] {
            set_choice(&mut prefs, "tabs.move_new_tab_active_pin", edge);
            assert_eq!(TabSettings(&prefs).new_tab(&tree, 0, 10, false), expected);
        }
    }

    #[test]
    fn button_and_general_new_tabs_have_independent_placement_choices() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        for (rule, expected) in [
            ("start", Placement::PanelStart),
            ("before", Placement::BeforeOpener(10)),
            ("after", Placement::AfterOpenerBranch(10)),
        ] {
            set_choice(&mut prefs, "tabs.move_new_tab", rule);
            let settings = TabSettings(&prefs);
            assert_eq!(settings.new_tab(&tree, 0, 10, false), expected, "{rule}");
            assert_eq!(settings.new_tab(&tree, 0, 10, true), Placement::PanelEnd);
        }
    }

    #[test]
    fn page_openers_support_panel_edges_and_relative_placement() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(20, 1, Placement::PanelEnd);
        set_choice(&mut prefs, "tabs.move_new_tab", "start");
        for (rule, panel, expected) in [
            ("start", 0, Placement::PanelStart),
            ("end", 0, Placement::PanelEnd),
            ("before", 0, Placement::BeforeOpener(10)),
            ("sibling", 0, Placement::AfterOpenerBranch(10)),
            ("none", 1, Placement::PanelStart),
        ] {
            set_choice(&mut prefs, "tabs.move_new_tab_parent", rule);
            assert_eq!(
                TabSettings(&prefs).page_opened(&tree, 1, 20, 10),
                (panel, expected),
                "{rule}"
            );
        }
    }

    #[test]
    fn folded_opener_can_use_its_parent_for_placement() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::LastChildOf(10));
        tree.insert(12, 0, Placement::LastChildOf(11));
        tree.fold(11);
        assert_eq!(
            TabSettings(&prefs).page_opened(&tree, 0, 10, 11),
            (0, Placement::LastChildOf(11))
        );
        prefs
            .set("tabs.ignore_folded_parent", PrefValue::Bool(true))
            .unwrap();
        let settings = TabSettings(&prefs);
        assert_eq!(
            settings.page_opened(&tree, 0, 10, 11),
            (0, Placement::LastChildOf(10))
        );
        // Only a folded opener defers to its parent.
        assert_eq!(
            settings.page_opened(&tree, 0, 10, 12),
            (0, Placement::LastChildOf(12))
        );
        tree.fold(10);
        assert_eq!(
            settings.page_opened(&tree, 0, 10, 10),
            (0, Placement::PanelEnd)
        );
    }

    #[test]
    fn pinned_opener_can_place_page_opened_tabs_at_panel_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        set_choice(&mut prefs, "tabs.move_new_tab_pin", "end");
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.set_pinned(10, true);
        tree.insert(20, 1, Placement::PanelEnd);
        assert_eq!(
            TabSettings(&prefs).page_opened(&tree, 1, 20, 10),
            (1, Placement::PanelEnd)
        );
    }

    #[test]
    fn unmanaged_open_after_an_unrelated_child_uses_panel_tail_not_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        set_choice(&mut prefs, "tabs.move_new_tab_parent", "default");
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(20, 0, Placement::PanelEnd);
        tree.insert(21, 0, Placement::LastChildOf(20));
        let (_, placement) = TabSettings(&prefs).page_opened(&tree, 0, 10, 10);
        assert_eq!(placement, Placement::PanelEnd);
        tree.insert(30, 0, placement);
        assert_eq!(tree.panel_tab_ids(0, false), [10, 20, 21, 30]);
        assert_eq!(tree.parent(30), None);
    }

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
    fn unmanaged_page_open_keeps_its_index_and_only_indents_after_the_opener_branch() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        prefs
            .set("tabs.move_new_tab_parent", PrefValue::Str("default".into()))
            .unwrap();
        let mut tree = TabTree::new();
        tree.insert(10, 0, Placement::PanelEnd);
        tree.insert(11, 0, Placement::LastChildOf(10));
        assert_eq!(
            TabSettings(&prefs).page_opened(&tree, 0, 10, 10),
            (0, Placement::AfterOpenerBranch(10))
        );
        prefs
            .set("tabs.move_new_tab_parent_indent", PrefValue::Bool(true))
            .unwrap();
        let settings = TabSettings(&prefs);
        let placement = if cfg!(feature = "panels") {
            Placement::LastChildOf(10)
        } else {
            Placement::AfterOpenerBranch(10)
        };
        assert_eq!(settings.page_opened(&tree, 0, 10, 10), (0, placement));
        // Indenting needs tree mode.
        prefs.set("tabs.tree", PrefValue::Bool(false)).unwrap();
        assert_eq!(
            TabSettings(&prefs).page_opened(&tree, 0, 10, 10),
            (0, Placement::AfterOpenerBranch(10))
        );
        prefs.set("tabs.tree", PrefValue::Bool(true)).unwrap();
        let settings = TabSettings(&prefs);
        tree.insert(20, 0, Placement::PanelEnd);
        let (_, placement) = settings.page_opened(&tree, 0, 10, 10);
        tree.insert(30, 0, placement);
        assert_eq!(tree.panel_tab_ids(0, false), [10, 11, 20, 30]);
        assert_eq!(tree.parent(30), None);
    }

    #[test]
    fn unmanaged_open_after_a_later_sibling_stays_at_the_sibling_level() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        set_choice(&mut prefs, "tabs.move_new_tab_parent", "default");
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(10, 0, Placement::LastChildOf(1));
        tree.insert(20, 0, Placement::LastChildOf(1));
        let (_, placement) = TabSettings(&prefs).page_opened(&tree, 0, 10, 10);
        tree.insert(30, 0, placement);
        assert_eq!(tree.panel_tab_ids(0, false), [1, 10, 20, 30]);
        assert_eq!(tree.parent(30), Some(1));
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
