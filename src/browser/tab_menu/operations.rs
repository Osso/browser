use std::collections::HashSet;

use gpui_kit::{Context, Window};

use super::{Action, Browser, NamedRow, Row};
use crate::browser::copy_tabs::named_templates;
use crate::engine::TabId;
use crate::tabs::TabTree;

#[derive(Clone, Copy)]
pub(in crate::browser) enum RelatedTabs {
    UnloadOthers,
    Descendants,
    Branch,
    Above,
    Below,
    Others,
}

const RELATED_ACTIONS: &[(&str, &str, RelatedTabs)] = &[
    (
        "unload_others",
        "Unload other tabs",
        RelatedTabs::UnloadOthers,
    ),
    (
        "close_descendants",
        "Close descendants",
        RelatedTabs::Descendants,
    ),
    ("close_branch", "Close branch", RelatedTabs::Branch),
    ("close_above", "Close tabs above", RelatedTabs::Above),
    ("close_below", "Close tabs below", RelatedTabs::Below),
    ("close_others", "Close other tabs", RelatedTabs::Others),
];

impl Browser {
    pub(super) fn optional_tab_rows(&self, ids: &[TabId], pinned: bool) -> Vec<NamedRow> {
        let groups = self.prefs.borrow().bool("tabs.tree") && !pinned;
        let mut rows = vec![
            ("group", Row::conditional("Group", groups, Action::Group)),
            (
                "flatten",
                Row::conditional(
                    "Flatten",
                    groups && self.tree.can_flatten(ids),
                    Action::Flatten,
                ),
            ),
            ("paste", Row::action("Paste tabs", Action::Paste(None))),
            (
                "dedupe",
                Row::conditional(
                    "Close duplicates",
                    !self.find_panel_duplicates(ids).is_empty(),
                    Action::CloseDuplicates,
                ),
            ),
        ];
        let can_clear = ids.iter().any(|&id| self.can_clear_tab_cookies(id));
        rows.push((
            "clear_site_data",
            Row::conditional("Clear site cookies", can_clear, Action::ClearSiteCookies),
        ));
        rows.extend(self.copy_template_menu().map(|row| ("copy_templates", row)));
        rows.extend(RELATED_ACTIONS.iter().map(|&(id, label, target)| {
            let related = self.tree.related_menu_tabs(ids, target);
            let enabled = if matches!(target, RelatedTabs::UnloadOthers) {
                self.can_unload(&related)
            } else {
                !related.is_empty() && self.tabs.len() > related.len()
            };
            (
                id,
                Row::conditional(label, enabled, Action::Related(target)),
            )
        }));
        rows
    }

    fn can_clear_tab_cookies(&self, id: TabId) -> bool {
        self.tabs
            .get(&id)
            .and_then(|tab| url::Url::parse(&tab.url).ok())
            .is_some_and(|url| matches!(url.scheme(), "http" | "https"))
    }

    pub(in crate::browser) fn clear_tab_cookies(&self, ids: &[TabId]) {
        for id in ids.iter().filter(|&&id| self.can_clear_tab_cookies(id)) {
            let tab = &self.tabs[id];
            self.engine.send(crate::engine::Command::ClearSiteCookies {
                window: self.window_controls.id,
                container: tab.container.clone(),
                url: tab.url.clone(),
            });
        }
    }

    fn copy_template_menu(&self) -> Option<Row> {
        let prefs = self.prefs.borrow();
        let rows: Vec<_> = named_templates(prefs.str("sidebar.copy_templates"))
            .map(|(name, template)| {
                Row::action(name.to_owned(), Action::CopyTemplate(template.to_owned()))
            })
            .collect();
        (!rows.is_empty()).then(|| Row::submenu("Copy with template", rows))
    }

    pub(in crate::browser) fn edit_menu_layout(
        &mut self,
        pref: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_config(window, cx);
        self.config_page.update(cx, |config, cx| {
            config.edit_menu_preference(pref, window, cx)
        });
    }

    pub(super) fn run_related_tab_action(
        &mut self,
        ids: &[TabId],
        target: RelatedTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.tree.related_menu_tabs(ids, target);
        match target {
            RelatedTabs::UnloadOthers => self.unload_tabs(&tabs, window, cx),
            RelatedTabs::Branch => self.close_branches(&tabs, window, cx),
            _ => self.close_tabs_without_children(&tabs, window, cx),
        }
    }
}

impl TabTree {
    fn related_menu_tabs(&self, ids: &[TabId], target: RelatedTabs) -> Vec<TabId> {
        let Some((&first, _)) = ids.split_first() else {
            return Vec::new();
        };
        let pinned = self.is_pinned(first);
        match target {
            RelatedTabs::UnloadOthers => self.other_menu_tabs(ids, true),
            RelatedTabs::Descendants => self.menu_descendants(ids),
            _ if pinned => Vec::new(),
            RelatedTabs::Branch => self.branch_roots(ids),
            RelatedTabs::Others => self.other_menu_tabs(ids, false),
            RelatedTabs::Above => self.menu_tabs_on_side(first, false),
            RelatedTabs::Below => self.menu_tabs_on_side(*ids.last().unwrap_or(&first), true),
        }
    }

    fn other_menu_tabs(&self, ids: &[TabId], include_pins: bool) -> Vec<TabId> {
        let Some(panel) = self.panel(ids[0]) else {
            return Vec::new();
        };
        let selected: HashSet<_> = ids.iter().copied().collect();
        self.panel_tab_ids(panel, include_pins)
            .into_iter()
            .filter(|id| !selected.contains(id))
            .collect()
    }

    fn menu_descendants(&self, ids: &[TabId]) -> Vec<TabId> {
        self.branch_roots(ids)
            .into_iter()
            .flat_map(|root| self.branch(root).into_iter().skip(1))
            .collect()
    }

    fn menu_tabs_on_side(&self, id: TabId, after: bool) -> Vec<TabId> {
        let Some(panel) = self.panel(id) else {
            return Vec::new();
        };
        let tabs = self.panel_tab_ids(panel, false);
        let Some(index) = tabs.iter().position(|&tab| tab == id) else {
            return Vec::new();
        };
        if after {
            tabs[index + 1..].to_vec()
        } else {
            tabs[..index].to_vec()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RelatedTabs, TabTree};
    use crate::tabs::Placement;

    #[test]
    fn pinned_menu_tabs_have_no_branch_sibling_or_side_targets() {
        let mut tree = TabTree::new();
        for id in [1, 2, 3] {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        tree.set_pinned(2, true);
        for target in [
            RelatedTabs::Branch,
            RelatedTabs::Others,
            RelatedTabs::Above,
            RelatedTabs::Below,
        ] {
            assert!(tree.related_menu_tabs(&[2], target).is_empty());
        }
        assert_eq!(
            tree.related_menu_tabs(&[2], RelatedTabs::UnloadOthers),
            [1, 3]
        );
    }

    #[test]
    fn menu_close_ranges_use_outer_selected_rows_and_exclude_pins() {
        let mut tree = TabTree::new();
        tree.insert(9, 0, Placement::PanelStart);
        tree.set_pinned(9, true);
        tree.insert(11, 0, Placement::PanelEnd);
        tree.insert(22, 0, Placement::PanelEnd);
        tree.insert(55, 0, Placement::LastChildOf(22));
        tree.insert(66, 0, Placement::PanelEnd);
        tree.insert(88, 0, Placement::PanelEnd);
        tree.insert(90, 7, Placement::PanelEnd);
        assert_eq!(tree.related_menu_tabs(&[22, 66], RelatedTabs::Above), [11]);
        assert_eq!(tree.related_menu_tabs(&[22, 66], RelatedTabs::Below), [88]);
        assert_eq!(
            tree.related_menu_tabs(&[22, 66], RelatedTabs::Others),
            [11, 55, 88]
        );
        assert_eq!(
            tree.related_menu_tabs(&[22, 66], RelatedTabs::Descendants),
            [55]
        );
        assert_eq!(
            tree.related_menu_tabs(&[22, 66], RelatedTabs::UnloadOthers),
            [9, 11, 55, 88]
        );
    }
}
