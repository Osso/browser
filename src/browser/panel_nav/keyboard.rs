use super::{Browser, Entry, NavMode, NavPlan, PanelShortcutTarget};

impl NavPlan {
    fn keyboard_order(&self, inline: bool) -> Vec<(Entry, Option<usize>)> {
        let picker = self
            .visible
            .iter()
            .position(|entry| *entry == Entry::Picker);
        let split = if inline { None } else { picker }.unwrap_or(self.visible.len());
        let (before, after) = self.visible.split_at(split);
        let hidden = self
            .hidden
            .iter()
            .copied()
            .enumerate()
            .map(|(index, entry)| (entry, Some(index)));
        before
            .iter()
            .copied()
            .map(|entry| (entry, None))
            .chain(hidden)
            .chain(after.iter().copied().map(|entry| (entry, None)))
            .filter(|(entry, _)| matches!(entry, Entry::Panel(_) | Entry::Auxiliary(_)))
            .collect()
    }

    fn numbered_panel(&self, index: usize) -> Option<Entry> {
        self.configured_panels.get(index).copied()
    }
}

impl Browser {
    pub(in crate::browser) fn numbered_nav_target(
        &self,
        index: usize,
    ) -> Option<PanelShortcutTarget> {
        let plan = self.plan_nav(self.nav_mode());
        if let Some(entry) = plan.numbered_panel(index) {
            return self.nav_target(entry);
        }
        let prefs = self.prefs.borrow();
        let launchers = [
            #[cfg(feature = "bookmarks")]
            ("sidebar.subpanel_bookmarks", super::NavControl::Bookmarks),
            #[cfg(feature = "history")]
            ("sidebar.subpanel_history", super::NavControl::History),
        ];
        launchers
            .into_iter()
            .filter(|(pref, _)| prefs.bool(pref))
            .nth(index - plan.configured_panels.len())
            .and_then(|(_, launcher)| self.nav_target(Entry::Control(launcher)))
    }

    pub(in crate::browser) fn ordered_nav_targets(
        &self,
    ) -> Vec<(PanelShortcutTarget, Option<usize>)> {
        let mode = self.nav_mode();
        self.plan_nav(mode)
            .keyboard_order(mode == NavMode::Inline)
            .into_iter()
            .filter_map(|(entry, picker_index)| Some((self.nav_target(entry)?, picker_index)))
            .collect()
    }

    pub(in crate::browser) fn reveal_nav_target(&mut self, target: PanelShortcutTarget) {
        let picker = self
            .ordered_nav_targets()
            .into_iter()
            .find_map(|(entry, picker)| if entry == target { Some(picker) } else { None })
            .flatten();
        self.hidden_panels_open = picker.is_some() && self.nav_mode() != NavMode::Hidden;
        if let Some(index) = picker {
            self.commands.picker_scroll.scroll_to_item(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, NavMode, NavPlan};
    use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind, Panel, nav_items};
    use crate::prefs::Prefs;

    #[test]
    fn numbering_uses_configured_mixed_order_even_when_a_panel_is_hidden() {
        let mut plan = NavPlan::default();
        plan.add_entry(Entry::Panel(21), false);
        plan.add_entry(Entry::Auxiliary(6), true);
        plan.add_entry(Entry::Panel(37), false);
        plan.insert_picker();
        assert_eq!(plan.numbered_panel(0), Some(Entry::Panel(21)));
        assert_eq!(plan.numbered_panel(1), Some(Entry::Auxiliary(6)));
        assert_eq!(plan.numbered_panel(2), Some(Entry::Panel(37)));
        assert_eq!(plan.numbered_panel(3), None);
    }

    #[test]
    fn all_ten_numbers_follow_saved_mixed_order_after_reload() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let mut layout = prefs.panel_layout().clone();
        let kind = {
            #[cfg(feature = "bookmarks")]
            {
                AuxiliaryPanelKind::Bookmarks
            }
            #[cfg(not(feature = "bookmarks"))]
            {
                AuxiliaryPanelKind::History
            }
        };
        let mut archive = AuxiliaryPanel::new(kind);
        archive.name = "Archive".into();
        archive.hidden = true;
        // Panels 0-4 are the defaults, including the Agent panel.
        assert_eq!(layout.save_auxiliary(archive), 5);
        for id in 6..=9 {
            let panel = Panel {
                name: format!("Sample {id}"),
                ..Panel::default()
            };
            assert_eq!(layout.insert(panel), id);
        }
        prefs.save_panel_layout(layout).unwrap();
        let tokens = "panel-8 sp-0 panel-5 panel-2 hdn panel-1 panel-9 sd-0 panel-4 panel-6 panel-7 panel-0 panel-3 panels settings";
        prefs.save_nav_order(tokens.into()).unwrap();
        let saved = Prefs::load(path).unwrap();
        let parsed = nav_items(saved.str("sidebar.nav_layout")).unwrap();
        let mut plan = NavPlan::build(&saved, parsed, NavMode::Wrap, |id| id == 9);
        plan.insert_picker();
        use Entry::{Auxiliary, Panel as TabPanel};
        let ordered = [
            TabPanel(8),
            Auxiliary(5),
            TabPanel(2),
            TabPanel(1),
            TabPanel(9),
            TabPanel(4),
            TabPanel(6),
            TabPanel(7),
            TabPanel(0),
            TabPanel(3),
        ];
        assert_eq!(
            std::array::from_fn::<_, 10, _>(|index| plan.numbered_panel(index)),
            ordered.map(Some)
        );
        let traversed = plan.keyboard_order(false);
        assert_eq!(
            traversed[1..4],
            [
                (TabPanel(2), None),
                (Auxiliary(5), Some(0)),
                (TabPanel(9), Some(1))
            ]
        );
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn converted_panel_keeps_its_number_in_implicit_layout_after_reload() {
        use Entry::{Auxiliary, Panel};
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let mut layout = prefs.panel_layout().clone();
        let archive = AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks);
        layout.replace_tabs_with_bookmarks(1, archive).unwrap();
        prefs.save_panel_layout(layout).unwrap();

        let saved = Prefs::load(path).unwrap();
        let parsed = nav_items(saved.str("sidebar.nav_layout")).unwrap();
        let plan = NavPlan::build(&saved, parsed, NavMode::Wrap, |_| false);
        assert_eq!(plan.numbered_panel(0), Some(Panel(0)));
        assert_eq!(plan.numbered_panel(1), Some(Auxiliary(1)));
        assert_eq!(plan.numbered_panel(2), Some(Panel(2)));
    }

    #[test]
    fn navigation_visits_picker_rows_at_the_picker_or_after_inline_buttons() {
        use Entry::{Auxiliary, Panel, Picker};
        let plan = NavPlan {
            visible: vec![Panel(21), Picker, Auxiliary(6)],
            hidden: vec![Panel(37), Auxiliary(12)],
            ..NavPlan::default()
        };
        assert_eq!(
            plan.keyboard_order(false),
            [
                (Panel(21), None),
                (Panel(37), Some(0)),
                (Auxiliary(12), Some(1)),
                (Auxiliary(6), None)
            ]
        );
        assert_eq!(
            plan.keyboard_order(true),
            [
                (Panel(21), None),
                (Auxiliary(6), None),
                (Panel(37), Some(0)),
                (Auxiliary(12), Some(1))
            ]
        );
    }
}
