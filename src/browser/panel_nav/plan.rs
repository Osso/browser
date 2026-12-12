//! The persisted mixed order after applying launcher visibility and overflow.

use gpui_kit::Pixels;

use super::{Browser, NavMode, control_token, style};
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

const FOOTER_LAUNCHERS: &[(NavControl, &str)] = &[
    (
        NavControl::RecentlyClosed,
        "sidebar.subpanel_recently_closed",
    ),
    #[cfg(feature = "history")]
    (NavControl::History, "sidebar.subpanel_history"),
    #[cfg(feature = "bookmarks")]
    (NavControl::Bookmarks, "sidebar.subpanel_bookmarks"),
];

fn has_explicit_nav_control(prefs: &Prefs, control: NavControl) -> bool {
    let token = control_token(control);
    prefs
        .str("sidebar.nav_layout")
        .split_whitespace()
        .any(|item| item == token)
}

pub(super) fn footer_launchers(prefs: &Prefs) -> Vec<NavControl> {
    FOOTER_LAUNCHERS
        .iter()
        .copied()
        .filter(|&(control, pref)| prefs.bool(pref) && !has_explicit_nav_control(prefs, control))
        .map(|(control, _)| control)
        .collect()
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
        // The Agent panel appears only while agents have tabs in it, without a picker entry.
        let agent = prefs.panel_layout().agent_panel();
        if let Some(agent) = agent.filter(|&id| self.tree.panel_tab_ids(id, true).is_empty()) {
            plan.omit(Entry::Panel(agent));
        }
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
        let mut plan = Self::default();
        for item in layout.expand_nav_items(items) {
            match item {
                NavItem::Panel(id) => plan.add_panel(layout, id, &hide),
                other => plan.add_static(prefs, other, mode),
            }
        }
        plan
    }

    fn add_panel(&mut self, layout: &PanelLayout, id: PanelId, hide: &impl Fn(PanelId) -> bool) {
        if layout.find(id).is_some() {
            self.add_entry(Entry::Panel(id), hide(id));
        } else if let Some(panel) = layout.find_auxiliary(id) {
            #[cfg(not(feature = "bookmarks"))]
            if panel.kind == crate::panel_layout::AuxiliaryPanelKind::Bookmarks {
                return;
            }
            self.add_entry(Entry::Auxiliary(id), panel.hidden);
        }
    }

    fn add_static(&mut self, prefs: &Prefs, item: NavItem, mode: NavMode) {
        #[cfg(not(feature = "history"))]
        if item == NavItem::Control(NavControl::History) {
            return;
        }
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

    fn omit(&mut self, entry: Entry) {
        for entries in [
            &mut self.visible,
            &mut self.hidden,
            &mut self.configured_panels,
        ] {
            entries.retain(|&item| item != entry);
        }
    }

    pub(super) fn add_entry(&mut self, entry: Entry, hidden: bool) {
        self.configured_panels.push(entry);
        if hidden {
            self.hidden.push(entry);
        } else {
            self.visible.push(entry);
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
            #[cfg(feature = "bookmarks")]
            let matched = matches!(
                item,
                Entry::Control(NavControl::Bookmarks | NavControl::History)
            );
            #[cfg(not(feature = "bookmarks"))]
            let matched = matches!(item, Entry::Control(NavControl::History));
            matched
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
    use super::{
        Entry, NavControl, NavMode, NavPlan, footer_launchers, nav_items, scaled_px, style,
    };
    use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind};
    use crate::prefs::{PrefValue, Prefs};
    use crate::tabs::PanelId;

    fn inline_nav_plan(prefs: &Prefs, hide: impl Fn(PanelId) -> bool) -> NavPlan {
        let items = nav_items(prefs.str("sidebar.nav_layout")).unwrap();
        let mut plan = NavPlan::build(prefs, items, NavMode::Inline, hide);
        plan.limit_inline();
        plan.insert_picker();
        plan
    }

    #[test]
    fn default_launchers_appear_once_in_footer_and_never_in_picker() {
        use Entry::{Control, Panel, Picker};
        use NavControl::{AddPanel, RecentlyClosed, Settings};
        let dir = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        assert_eq!(
            footer_launchers(&prefs),
            [
                RecentlyClosed,
                #[cfg(feature = "history")]
                NavControl::History,
                #[cfg(feature = "bookmarks")]
                NavControl::Bookmarks,
            ]
        );

        let all_visible = inline_nav_plan(&prefs, |_| false);
        assert_eq!(
            all_visible.visible,
            [
                Panel(0),
                Panel(1),
                Panel(2),
                Panel(3),
                Panel(4),
                Control(AddPanel),
                Control(Settings)
            ]
        );
        assert!(all_visible.hidden.is_empty());

        let mut omitted = NavPlan::build(
            &prefs,
            nav_items(prefs.str("sidebar.nav_layout")).unwrap(),
            NavMode::Inline,
            |_| false,
        );
        omitted.omit(Panel(4));
        omitted.limit_inline();
        omitted.insert_picker();
        assert_eq!(
            omitted.visible,
            [
                Panel(0),
                Panel(1),
                Panel(2),
                Panel(3),
                Control(AddPanel),
                Control(Settings)
            ],
            "an omitted panel adds no picker"
        );
        assert!(omitted.hidden.is_empty() && !omitted.configured_panels.contains(&Panel(4)));

        let one_hidden = inline_nav_plan(&prefs, |id| id == 4);
        assert_eq!(
            one_hidden.visible,
            [
                Panel(0),
                Panel(1),
                Panel(2),
                Panel(3),
                Picker,
                Control(AddPanel),
                Control(Settings)
            ]
        );
        assert_eq!(one_hidden.hidden, [Panel(4)]);
    }

    #[test]
    fn explicit_launchers_and_named_panels_do_not_get_a_footer_copy() {
        use Entry::{Auxiliary, Control, Picker};
        use NavControl::RecentlyClosed;
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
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
        let archive = layout.save_auxiliary(archive);
        prefs.save_panel_layout(layout).unwrap();
        prefs
            .save_nav_order(
                #[cfg(feature = "history")]
                "bookmarks history recently_closed panels".into(),
                #[cfg(not(feature = "history"))]
                "bookmarks recently_closed panels".into(),
            )
            .unwrap();
        assert!(footer_launchers(&prefs).is_empty());
        let plan = inline_nav_plan(&prefs, |_| false);
        assert!(plan.visible.contains(&Picker));
        assert!(plan.hidden.contains(&Auxiliary(archive)));
        for control in [
            #[cfg(feature = "bookmarks")]
            NavControl::Bookmarks,
            #[cfg(feature = "history")]
            NavControl::History,
            RecentlyClosed,
        ] {
            assert_eq!(
                plan.visible
                    .iter()
                    .chain(&plan.hidden)
                    .filter(|&&entry| entry == Control(control))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn footer_compacts_when_controls_are_disabled_or_explicitly_placed() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        prefs
            .set("sidebar.subpanel_recently_closed", PrefValue::Bool(false))
            .unwrap();
        prefs.save_nav_order("panels history".into()).unwrap();
        #[cfg(feature = "bookmarks")]
        assert_eq!(footer_launchers(&prefs), [NavControl::Bookmarks]);
        #[cfg(not(feature = "bookmarks"))]
        assert!(footer_launchers(&prefs).is_empty());
    }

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

    #[test]
    fn inline_rail_drops_spacers_and_search_appears_only_in_dynamic_mode() {
        use Entry::{Control, Delimiter, Spacer};
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        prefs
            .save_nav_order("panels search sd-0 sp-1".into())
            .unwrap();
        let plan = |prefs: &Prefs, mode| {
            let items = nav_items(prefs.str("sidebar.nav_layout")).unwrap();
            NavPlan::build(prefs, items, mode, |_| false).visible[5..].to_vec()
        };
        assert_eq!(
            plan(&prefs, NavMode::Wrap),
            [Control(NavControl::Search), Delimiter(2), Spacer(3)]
        );
        assert_eq!(plan(&prefs, NavMode::Inline), [Control(NavControl::Search)]);
        prefs
            .set("search.bar_mode", PrefValue::Str("static".into()))
            .unwrap();
        assert_eq!(plan(&prefs, NavMode::Wrap), [Delimiter(2), Spacer(3)]);
    }

    #[test]
    fn inline_overflow_leaves_room_for_the_picker_and_drops_launchers_first() {
        use Entry::{Control, Panel, Picker};
        let limited = |visible: Vec<Entry>, hidden: Vec<Entry>| {
            let mut plan = NavPlan {
                visible,
                hidden,
                ..NavPlan::default()
            };
            plan.limit_inline();
            (plan.visible, plan.hidden)
        };
        let panels = |count: usize| (0..count).map(Panel).collect::<Vec<_>>();
        // The default sidebar width fits seven inline buttons.
        assert_eq!(limited(panels(7), vec![]), (panels(7), vec![]));
        let with_picker = [panels(7), vec![Picker]].concat();
        assert_eq!(limited(with_picker.clone(), vec![]), (with_picker, vec![]));
        assert_eq!(
            limited(panels(8), vec![]),
            (panels(6), vec![Panel(7), Panel(6)])
        );
        assert_eq!(
            limited(panels(7), vec![Panel(9)]),
            (panels(6), vec![Panel(9), Panel(6)])
        );
        #[cfg(feature = "bookmarks")]
        {
            let launchers = vec![
                Control(NavControl::Bookmarks),
                Control(NavControl::Settings),
            ];
            assert_eq!(
                limited([panels(6), launchers].concat(), vec![]),
                (
                    [panels(5), vec![Control(NavControl::Settings)]].concat(),
                    vec![Control(NavControl::Bookmarks), Panel(5)]
                )
            );
        }
        // Without panels or subpanel launchers, the first control overflows, never the picker.
        use NavControl::{AddPanel, Collapse, Expand, RecentlyClosed, Remute, Search, Settings};
        let controls = [
            AddPanel,
            Settings,
            Search,
            Remute,
            Collapse,
            Expand,
            RecentlyClosed,
        ]
        .map(Control);
        let inline = [vec![Picker], controls.to_vec()].concat();
        assert_eq!(limited(inline.clone(), vec![]), (inline.clone(), vec![]));
        // An already hidden panel needs the picker's slot, so the first control overflows.
        let (visible, hidden) = limited(inline, vec![Panel(9)]);
        assert_eq!(visible, [vec![Picker], controls[1..].to_vec()].concat());
        assert_eq!(hidden, [Panel(9), controls[0]]);
    }

    #[test]
    fn vertical_rail_reserves_the_picker_only_for_hidden_entries() {
        use Entry::{Delimiter, Panel, Picker};
        let limited = |visible: Vec<Entry>, hidden: Vec<Entry>, height: f32| {
            let mut plan = NavPlan {
                visible,
                hidden,
                ..NavPlan::default()
            };
            plan.limit_vertical(scaled_px(height));
            (plan.visible, plan.hidden)
        };
        let two_buttons = style::MARGIN * 2. + style::NAV_BUTTON * 2. + style::GRID_GAP;
        let fitting = vec![Panel(1), Panel(2), Picker];
        assert_eq!(
            limited(fitting.clone(), vec![], two_buttons),
            (fitting.clone(), vec![])
        );
        assert_eq!(
            limited(vec![Panel(1), Panel(2)], vec![Panel(9)], two_buttons),
            (vec![Panel(1)], vec![Panel(9), Panel(2)])
        );
        // An unmeasured rail keeps every entry.
        assert_eq!(
            limited(fitting.clone(), vec![Panel(9)], 0.),
            (fitting, vec![Panel(9)])
        );
        // The picker counts toward the budget only once entries overflow.
        assert_eq!(
            limited(
                vec![Panel(1), Panel(2), Panel(3), Picker],
                vec![],
                two_buttons
            ),
            (vec![Panel(1), Picker], vec![Panel(2), Panel(3)])
        );
        // One pixel short of two buttons leaves room for the picker only.
        assert_eq!(
            limited(vec![Panel(1), Panel(2)], vec![], two_buttons - 1.),
            (vec![], vec![Panel(1), Panel(2)])
        );
        // Dropped separators are not offered in the picker.
        assert_eq!(
            limited(
                vec![Panel(1), Delimiter(5), Panel(2)],
                vec![Panel(9)],
                two_buttons
            ),
            (vec![Panel(1)], vec![Panel(9), Panel(2)])
        );
    }
}
