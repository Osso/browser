//! The persisted mixed order after applying launcher visibility and overflow.

use std::collections::HashSet;

use gpui_kit::Pixels;

use super::{Browser, NavMode, style};
use crate::browser::style::scaled_px;
use crate::panel_layout::{NavControl, NavItem, PanelLayout, nav_items};
use crate::prefs::Prefs;
use crate::tabs::PanelId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Panel(PanelId),
    Auxiliary(PanelId),
    Control(NavControl),
    Spacer(usize),
    Delimiter(usize),
    Picker,
}

#[derive(Default)]
pub(super) struct NavPlan {
    pub(super) visible: Vec<Entry>,
    pub(super) hidden: Vec<Entry>,
    pub(super) configured_panels: Vec<Entry>,
}

impl Browser {
    pub(super) fn plan_nav(&self, mode: NavMode) -> NavPlan {
        let prefs = self.prefs.borrow();
        let items = nav_items(prefs.str("sidebar.nav_layout")).expect("validated nav layout");
        let mut plan = NavPlan::build(&prefs, items, mode, |id| {
            self.is_nav_panel_hidden(id, &prefs)
        });
        match mode {
            NavMode::Inline => plan.limit_inline(),
            NavMode::Left | NavMode::Right => {
                plan.limit_vertical(self.nav_popups.vertical_height.get())
            }
            NavMode::Wrap | NavMode::Hidden => {}
        }
        plan.insert_picker();
        plan
    }

    fn is_nav_panel_hidden(&self, panel: PanelId, prefs: &Prefs) -> bool {
        if self.manually_hidden_panels.contains(&panel) {
            return true;
        }
        let tabs = self.tree.panel_tab_ids(panel, true);
        if tabs.is_empty() {
            return prefs.bool("sidebar.hide_empty_panels");
        }
        prefs.bool("sidebar.hide_unloaded_panels") && tabs.iter().all(|&id| self.is_unloaded(id))
    }
}

impl NavPlan {
    pub(super) fn build(
        prefs: &Prefs,
        items: Vec<NavItem>,
        mode: NavMode,
        hide: impl Fn(PanelId) -> bool,
    ) -> Self {
        let layout = prefs.panel_layout();
        let panels = layout.panels().iter().map(|panel| panel.id);
        let auxiliary = layout.auxiliary_panels().iter().map(|panel| panel.id);
        let explicit: HashSet<_> = items
            .iter()
            .filter_map(|item| match item {
                NavItem::Panel(id) => Some(*id),
                _ => None,
            })
            .collect();
        let mut implicit = panels.chain(auxiliary).filter(|id| !explicit.contains(id));
        let mut plan = Self::default();
        for item in items {
            match item {
                NavItem::Panels => implicit
                    .by_ref()
                    .for_each(|id| plan.add_panel(layout, id, &hide)),
                NavItem::Panel(id) => plan.add_panel(layout, id, &hide),
                other => plan.add_static(prefs, other, mode),
            }
        }
        plan.insert_launchers(prefs);
        plan
    }

    fn add_panel(&mut self, layout: &PanelLayout, id: PanelId, hide: &impl Fn(PanelId) -> bool) {
        if layout.find(id).is_some() {
            self.add_entry(Entry::Panel(id), hide(id));
        } else if let Some(panel) = layout.find_auxiliary(id) {
            self.add_entry(Entry::Auxiliary(id), panel.hidden);
        }
    }

    fn add_static(&mut self, prefs: &Prefs, item: NavItem, mode: NavMode) {
        let entry = match item {
            NavItem::Control(NavControl::Search) if prefs.str("search.bar_mode") != "dynamic" => {
                return;
            }
            NavItem::Control(control) => Entry::Control(control),
            NavItem::Spacer(index) if mode != NavMode::Inline => Entry::Spacer(index),
            NavItem::Delimiter(index) if mode != NavMode::Inline => Entry::Delimiter(index),
            NavItem::Picker => Entry::Picker,
            _ => return,
        };
        self.visible.push(entry);
    }

    pub(super) fn add_entry(&mut self, entry: Entry, hidden: bool) {
        self.configured_panels.push(entry);
        if hidden {
            self.hidden.push(entry);
        } else {
            self.visible.push(entry);
        }
    }

    fn insert_launchers(&mut self, prefs: &Prefs) {
        let position = self
            .visible
            .iter()
            .position(|item| *item == Entry::Control(NavControl::Settings))
            .unwrap_or(self.visible.len());
        let shortcuts = [
            ("sidebar.subpanel_bookmarks", NavControl::Bookmarks),
            ("sidebar.subpanel_history", NavControl::History),
        ];
        let launchers = shortcuts
            .into_iter()
            .filter(|(key, control)| {
                prefs.bool(key) && !self.visible.contains(&Entry::Control(*control))
            })
            .map(|(_, control)| Entry::Control(control));
        let launchers: Vec<_> = launchers.collect();
        self.visible.splice(position..position, launchers);
        if prefs.bool("sidebar.subpanel_history") && prefs.bool("sidebar.history_subpanel") {
            self.hidden.push(Entry::Control(NavControl::History));
        }
        let recent = Entry::Control(NavControl::RecentlyClosed);
        let show_recent = prefs.bool("sidebar.subpanel_recently_closed");
        let displayed = self.visible.contains(&recent);
        if show_recent && !displayed {
            self.hidden.push(recent);
        }
    }

    pub(super) fn limit_inline(&mut self) {
        let capacity = ((style::SIDEBAR_WIDTH - style::GRID_INSET - style::MARGIN
            + style::GRID_GAP)
            / (style::NAV_MIN_INLINE_BUTTON + style::GRID_GAP)) as usize;
        let count = self
            .visible
            .iter()
            .filter(|&&entry| entry != Entry::Picker)
            .count();
        if count <= capacity && self.hidden.is_empty() {
            return;
        }
        for _ in capacity..=count {
            let overflow = self.inline_overflow_index();
            self.hidden.push(self.visible.remove(overflow));
        }
    }

    fn inline_overflow_index(&self) -> usize {
        let subpanel = self.visible.iter().position(|item| {
            matches!(
                item,
                Entry::Control(NavControl::Bookmarks | NavControl::History)
            )
        });
        subpanel
            .or_else(|| self.visible.iter().rposition(|item| item.is_panel()))
            .or_else(|| self.visible.iter().position(|item| *item != Entry::Picker))
            .expect("inline overflow has at least one item")
    }

    fn limit_vertical(&mut self, height: Pixels) {
        let available = height - scaled_px(style::MARGIN * 2.);
        let total: Pixels = self
            .visible
            .iter()
            .copied()
            .filter(|&entry| entry != Entry::Picker)
            .map(Entry::rail_pitch)
            .sum();
        let budget = available + scaled_px(style::GRID_GAP);
        if height <= Pixels::ZERO || (self.hidden.is_empty() && total <= budget) {
            return;
        }
        let mut remaining = budget - Entry::Picker.rail_pitch();
        let hidden = &mut self.hidden;
        self.visible.retain(|&entry| {
            let pitch = entry.rail_pitch();
            if entry == Entry::Picker {
                return true;
            }
            if pitch <= remaining {
                remaining -= pitch;
                return true;
            }
            if entry.is_button() {
                hidden.push(entry);
            }
            false
        });
    }

    pub(super) fn insert_picker(&mut self) {
        if self.hidden.is_empty() {
            self.visible.retain(|&entry| entry != Entry::Picker);
            return;
        }
        if self.visible.contains(&Entry::Picker) {
            return;
        }
        let after_panels = self.visible.iter().rposition(|entry| entry.is_panel());
        self.visible
            .insert(after_panels.map_or(0, |index| index + 1), Entry::Picker);
    }
}

impl Entry {
    fn is_panel(self) -> bool {
        matches!(self, Self::Panel(_) | Self::Auxiliary(_))
    }

    fn is_button(self) -> bool {
        !matches!(self, Self::Spacer(_) | Self::Delimiter(_))
    }

    fn rail_pitch(self) -> Pixels {
        let size = if self.is_button() {
            style::NAV_BUTTON
        } else {
            style::NAV_CONTROL_SPACER
        };
        scaled_px(size + style::GRID_GAP)
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, NavControl, NavPlan, scaled_px, style};

    #[test]
    fn short_vertical_rail_reserves_picker_position_and_keeps_overflow_reachable() {
        use Entry::{Auxiliary, Control, Delimiter, Panel, Picker};
        let mut plan = NavPlan {
            visible: vec![
                Panel(4),
                Picker,
                Delimiter(3),
                Auxiliary(8),
                Panel(9),
                Control(NavControl::Settings),
            ],
            hidden: vec![Panel(2)],
            ..NavPlan::default()
        };
        let height = style::MARGIN * 2.
            + style::NAV_BUTTON * 3.
            + style::GRID_GAP * 3.
            + style::NAV_CONTROL_SPACER;
        plan.limit_vertical(scaled_px(height));
        plan.insert_picker();
        assert_eq!(plan.visible, [Panel(4), Picker, Delimiter(3), Auxiliary(8)]);
        assert_eq!(
            plan.hidden,
            [Panel(2), Panel(9), Control(NavControl::Settings)]
        );
    }
}
