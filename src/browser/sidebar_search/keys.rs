use gpui_kit::*;

use super::{Browser, Destination, Direction, ResultKey, next_result};
#[cfg(any(test, feature = "panels"))]
use crate::browser::commands::PanelShortcutTarget;
use crate::browser::sidebar::reveal_tab_list_item;
use crate::browser::style::{self, scaled_px};
use crate::browser::tab_menu::Target;
#[cfg(any(test, feature = "panels"))]
use crate::settings::SearchShortcut;

impl Browser {
    pub(in crate::browser) fn intercept_sidebar_search_keys(
        &self,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let focus = self.sidebar_search.input.read(cx).focus_handle(cx);
        let browser = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            if focus.is_focused(window) {
                let _ = browser.update(cx, |this, cx| {
                    this.dispatch_search_key(&event.keystroke, window, cx)
                });
            }
        })
    }

    pub(super) fn move_search_selection(
        &mut self,
        direction: Direction,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_search_focused(window, cx) {
            cx.stop_propagation();
            self.step_search_result(direction, false, cx);
        }
    }

    pub(in crate::browser) fn step_search_result(
        &mut self,
        direction: Direction,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        match self.sidebar_destination() {
            Destination::History => self.step_history_result(direction, extend, cx),
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks => self.step_bookmark_selection(direction, extend, cx),
            Destination::Tabs(_) => self.step_filtered_tab(direction, extend, cx),
        }
    }

    pub(in crate::browser) fn step_history_result(
        &self,
        _direction: Direction,
        _extend: bool,
        _cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "history")]
        self.history_panel.update(_cx, |history, cx| {
            history.step_visit(_direction, _extend, cx)
        });
    }

    fn step_filtered_tab(&mut self, direction: Direction, extend: bool, cx: &mut Context<Self>) {
        let results = self.search_results();
        let cursor = results
            .iter()
            .position(|(_, key)| self.sidebar_search.selected(key));
        let current = cursor.or_else(|| {
            results
                .iter()
                .position(|(_, key)| self.result_is_selected(key))
        });
        let Some(index) = next_result(current, results.len(), direction) else {
            return;
        };
        #[cfg(feature = "bookmarks")]
        let (row, ResultKey::Tab(tab)) = results[index] else {
            return;
        };
        #[cfg(not(feature = "bookmarks"))]
        let (row, ResultKey::Tab(tab)) = results[index];
        let anchor =
            self.commands
                .selection_anchor
                .or_else(|| match current.map(|ix| &results[ix].1) {
                    Some(ResultKey::Tab(id)) => Some(*id),
                    _ => None,
                });
        self.select_filtered_tab(tab, extend.then_some(anchor).flatten());
        reveal_tab_list_item(&self.sidebar_search.tab_list, row);
        cx.notify();
    }

    fn select_filtered_tab(
        &mut self,
        tab: crate::engine::TabId,
        anchor: Option<crate::engine::TabId>,
    ) {
        self.sidebar_search.selected = Some(ResultKey::Tab(tab));
        let scope = self.tab_selection_scope(tab);
        self.select_tab_range(&scope, anchor.unwrap_or(tab), tab);
    }

    fn dispatch_search_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if selects_all_results(key) {
            self.toggle_search_result_selection(cx);
            return;
        }
        if opens_result_menu(key) {
            self.open_search_result_menu(window, cx);
        } else {
            #[cfg(feature = "panels")]
            self.preview_search_shortcut(key, cx);
        }
    }

    #[cfg(feature = "panels")]
    fn preview_search_shortcut(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let destination = {
            let prefs = self.prefs.borrow();
            [
                #[cfg(feature = "bookmarks")]
                ("search.bookmarks_shortcut", Destination::Bookmarks),
                #[cfg(feature = "history")]
                ("search.history_shortcut", Destination::History),
            ]
            .into_iter()
            .find_map(|(name, destination)| {
                shortcut_matches(prefs.str(name), key).then_some(destination)
            })
        };
        let Some(destination) = destination else {
            return;
        };
        cx.stop_propagation();
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        self.sidebar_search.preview = self.next_search_panel_preview(destination);
        self.refresh_search_results(cx);
    }

    #[cfg(feature = "panels")]
    fn next_search_panel_preview(&self, view: Destination) -> Option<PanelShortcutTarget> {
        let current = self.current_panel_target();
        let launcher = PanelShortcutTarget::View(view);
        let prefs = self.prefs.borrow();
        let launcher_enabled = match view {
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks => prefs.bool("sidebar.subpanel_bookmarks"),
            #[cfg(feature = "history")]
            Destination::History => prefs.bool("sidebar.subpanel_history"),
            #[cfg(not(feature = "history"))]
            Destination::History => false,
            Destination::Tabs(_) => false,
        };
        if launcher_enabled && matches!(self.current_destination(), Destination::Tabs(_)) {
            return (current != launcher).then_some(launcher);
        }
        let layout = prefs.panel_layout();
        let candidates = layout
            .auxiliary_panels()
            .iter()
            .filter(|panel| !panel.hidden)
            .map(|panel| PanelShortcutTarget::Auxiliary(panel.id, panel.kind))
            .filter(|target| target.destination() == view);
        next_auxiliary_preview(candidates, current).or_else(|| {
            let already_showing = current.destination() == view;
            (launcher_enabled && !already_showing).then_some(launcher)
        })
    }

    pub(in crate::browser) fn open_search_result_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        if self.sidebar_destination() == Destination::History {
            self.open_history_keyboard_menu(cx);
            return;
        }
        let results = self.search_results();
        let chosen = results
            .iter()
            .find(|(_, key)| self.sidebar_search.selected(key))
            .or_else(|| results.iter().find(|(_, key)| self.result_is_selected(key)));
        let Some((index, key)) = chosen.or_else(|| results.first()) else {
            return;
        };
        let bounds = match key {
            ResultKey::Tab(_) => self.sidebar_search.tab_list.bounds_for_item(*index),
            #[cfg(feature = "bookmarks")]
            ResultKey::Bookmark(_) => self.sidebar_search.scroll.bounds_for_item(*index),
        };
        let origin = bounds.map_or_else(search_menu_origin, |bounds| bounds.bottom_left());
        cx.stop_propagation();
        match key {
            ResultKey::Tab(id) => self.open_tab_menu(Target::Tab(*id), origin, window, cx),
            #[cfg(feature = "bookmarks")]
            ResultKey::Bookmark(id) => self.open_bookmark_menu(*id, origin, window, cx),
        }
    }

    pub(in crate::browser) fn open_history_keyboard_menu(&self, _cx: &mut Context<Self>) {
        #[cfg(feature = "history")]
        {
            let opened = self
                .history_panel
                .update(_cx, |history, cx| history.open_selected_visit_menu(cx));
            if opened {
                _cx.stop_propagation();
            }
        }
    }

    fn toggle_search_result_selection(&mut self, cx: &mut Context<Self>) {
        self.sidebar_search.pending = None;
        self.apply_sidebar_query(cx);
        if self.sidebar_search.needle().is_none() {
            return;
        }
        #[cfg(feature = "bookmarks")]
        if self.sidebar_destination() == Destination::Bookmarks {
            cx.stop_propagation();
            self.toggle_bookmark_search_results(cx);
            return;
        }
        let matched = self.search_tab_ids();
        if matched.is_empty() {
            return;
        }
        cx.stop_propagation();
        let already_selected = matched.iter().all(|tab| self.selection.contains(*tab));
        self.sidebar_search.selected = None;
        if already_selected {
            self.selection.clear();
        } else {
            self.selection.select_ids(matched);
        }
        cx.notify();
    }
}

fn search_menu_origin() -> Point<Pixels> {
    let y = style::SIDEBAR_TOP + style::NAV_HEIGHT + style::SIDEBAR_SEARCH_HEIGHT;
    point(scaled_px(style::MARGIN), scaled_px(y))
}

#[cfg(any(test, feature = "panels"))]
fn next_auxiliary_preview(
    mut panels: impl Iterator<Item = PanelShortcutTarget>,
    current: PanelShortcutTarget,
) -> Option<PanelShortcutTarget> {
    let first = panels.next()?;
    if first != current && !panels.by_ref().any(|target| target == current) {
        return Some(first);
    }
    panels.next()
}

fn selects_all_results(key: &Keystroke) -> bool {
    let mods = &key.modifiers;
    let control_shift = mods.control && mods.shift;
    let extra_modifiers = mods.alt || mods.platform;
    control_shift && !extra_modifiers && key.key.eq_ignore_ascii_case("a")
}

fn opens_result_menu(key: &Keystroke) -> bool {
    key.key == "menu" || (key.key == "f10" && key.modifiers.shift)
}

#[cfg(any(test, feature = "panels"))]
fn shortcut_matches(preference: &str, key: &Keystroke) -> bool {
    let Some(shortcut) = SearchShortcut::parse(preference) else {
        return false;
    };
    let actual = &key.modifiers;
    let modifiers_match = shortcut.ctrl == actual.control
        && shortcut.alt == actual.alt
        && shortcut.meta == actual.platform;
    modifiers_match && !actual.shift && shortcut.key.eq_ignore_ascii_case(&key.key)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Keystroke, Modifiers};

    use super::{
        Destination, PanelShortcutTarget, next_auxiliary_preview, opens_result_menu,
        selects_all_results, shortcut_matches,
    };
    use crate::panel_layout::AuxiliaryPanelKind::Bookmarks;

    /// A keystroke from `ctrl`, `alt`, `shift` and `super` prefixes joined with `-`.
    fn key(chord: &str) -> Keystroke {
        let mut parts: Vec<_> = chord.split('-').collect();
        let key = parts.pop().unwrap();
        let has = |name| parts.contains(&name);
        Keystroke {
            modifiers: Modifiers {
                control: has("ctrl"),
                alt: has("alt"),
                shift: has("shift"),
                platform: has("super"),
                function: false,
            },
            key: key.into(),
            key_char: None,
        }
    }

    #[test]
    fn select_all_results_needs_exactly_control_and_shift() {
        assert!(selects_all_results(&key("ctrl-shift-a")));
        assert!(selects_all_results(&key("ctrl-shift-A")));
        for chord in [
            "ctrl-a",
            "shift-a",
            "ctrl-shift-alt-a",
            "ctrl-shift-super-a",
            "ctrl-shift-b",
        ] {
            assert!(!selects_all_results(&key(chord)), "{chord}");
        }
    }

    #[test]
    fn destination_shortcuts_match_their_exact_modifiers_in_any_letter_case() {
        assert!(shortcut_matches("Ctrl+B", &key("ctrl-b")));
        assert!(shortcut_matches("alt+h", &key("alt-H")));
        assert!(shortcut_matches("Meta+Y", &key("super-y")));
        for chord in ["ctrl-alt-b", "ctrl-super-b", "ctrl-shift-b", "b", "ctrl-c"] {
            assert!(!shortcut_matches("Ctrl+B", &key(chord)), "{chord}");
        }
        assert!(!shortcut_matches("Ctrl+Bad", &key("ctrl-b")));
    }

    #[test]
    fn the_menu_key_and_shift_f10_open_the_result_menu() {
        assert!(opens_result_menu(&key("menu")));
        assert!(opens_result_menu(&key("shift-f10")));
        assert!(!opens_result_menu(&key("f10")));
    }

    #[test]
    fn alternate_search_advances_through_distinct_panels_before_restoring_the_origin() {
        let first = PanelShortcutTarget::Auxiliary(42, Bookmarks);
        let second = PanelShortcutTarget::Auxiliary(87, Bookmarks);
        let origin = PanelShortcutTarget::View(Destination::History);
        assert_eq!(
            next_auxiliary_preview([first, second].into_iter(), origin),
            Some(first)
        );
        assert_eq!(
            next_auxiliary_preview([first, second].into_iter(), first),
            Some(second)
        );
        assert_eq!(
            next_auxiliary_preview([first, second].into_iter(), second),
            None
        );
    }
}
