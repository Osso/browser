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
            .filter_map(|(index, entry)| {
                (!self.visible.contains(&entry)).then_some((entry, Some(index)))
            });
        before
            .iter()
            .copied()
            .map(|entry| (entry, None))
            .chain(hidden)
            .chain(after.iter().copied().map(|entry| (entry, None)))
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
        let plan = self.plan_nav(self.nav_mode() == NavMode::Inline);
        if let Some(entry) = plan.numbered_panel(index) {
            return self.nav_target(entry);
        }
        let prefs = self.prefs.borrow();
        let launchers = [
            ("sidebar.subpanel_bookmarks", super::NavControl::Bookmarks),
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
        let inline = self.nav_mode() == NavMode::Inline;
        self.plan_nav(inline)
            .keyboard_order(inline)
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
    use super::{Entry, NavPlan};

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
                (Picker, None),
                (Auxiliary(6), None)
            ]
        );
        assert_eq!(
            plan.keyboard_order(true),
            [
                (Panel(21), None),
                (Picker, None),
                (Auxiliary(6), None),
                (Panel(37), Some(0)),
                (Auxiliary(12), Some(1))
            ]
        );
    }
}
